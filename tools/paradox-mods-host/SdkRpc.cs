using System.Security.Cryptography;
using System.Text.Json;
using PDX.SDK;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Configuration;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Internal;
using PDX.SDK.Contracts.Logging;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Models;
using LegalDocument = PDX.SDK.Contracts.Service.Legal.Models.Document;

internal static class SdkRpc
{
    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web);

    private sealed record Request(string Action, string AccountId, string SessionToken, int PlaysetId,
        int ModId, string? Version, bool? Enabled, int[]? Order, string? DocumentKey,
        Receipt[]? Receipts, string? PlaysetName);
    private sealed record Receipt(string Title, string Kind, string Key);
    private sealed record Member(int Id, bool Enabled, string? Version, int Order, string Name);

    public static async Task<int> Run(string game, string suppliedRoot)
    {
        var output = Console.Out;
        Console.SetOut(TextWriter.Null);
        object reply;
        try
        {
            if (!ValidGame(game) || !Path.IsPathFullyQualified(suppliedRoot))
                throw new RpcFailure("invalid_request");
            var request = await JsonSerializer.DeserializeAsync<Request>(Console.OpenStandardInput(), JsonOptions);
            if (request is null || string.IsNullOrWhiteSpace(request.AccountId)
                || string.IsNullOrWhiteSpace(request.SessionToken) || request.SessionToken.Length > 16_384)
                throw new RpcFailure("invalid_request");
            var root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(suppliedRoot));
            if (Path.GetPathRoot(root) == root)
                throw new RpcFailure("invalid_root");
            Directory.CreateDirectory(root);
            using var disk = new PrivateDiskIo(root);
            _ = disk.PathExists(root);
            // The official SDK tracks per-install notices by title in its machine cache.
            // Restore only previous explicit confirmations, never the session database.
            var receipts = request.Receipts ?? [];
            disk.SeedSession(JsonSerializer.SerializeToUtf8Bytes(new
            {
                SessionToken = request.SessionToken,
                Namespace = game,
                ViewedDocuments = receipts.Select(r => r.Title).ToArray()
            }));
            var config = new Config
            {
                Environment = BackendEnvironment.Live,
                Ecosystem = Ecosystem.Steam,
                UserIdType = "steam",
                DiskIORoot = root,
                DiskIOHandler = disk,
                Logger = new QuietLogger(),
                StandardTelemetryEnabled = false,
                SkipLegalChecksAndEnableTelemetry = false
            };
            config.Mods.RootPath = Path.Combine(root, "mods");
            var context = await Context.Create(Platform.Windows, game, config)
                .WaitAsync(TimeSpan.FromSeconds(15));
            try
            {
                var startup = await context.Account.Startup().WaitAsync(TimeSpan.FromSeconds(20));
                if (startup?.IsLoggedIn != true || startup.UserId != request.AccountId)
                    throw new RpcFailure("account_unverified");
                var pending = startup.LegalDocuments ?? [];
                // A title can stay the same across revisions. Recheck the actual
                // document before relying on a title-only SDK cache entry.
                foreach (var receipt in receipts)
                {
                    if (pending.Any(d => d.Title == receipt.Title)) continue;
                    var current = await context.Legal.DownloadDocument(receipt.Title, receipt.Kind);
                    Require(current);
                    if (current.Document == null || current.Document.Title != receipt.Title)
                        throw new RpcFailure("document_changed");
                    if (DocumentKey(current.Document) != receipt.Key)
                        pending.Add(current.Document);
                }
                if (request.Action == "legal")
                {
                    var documents = pending?.Select(d => new {
                        key = DocumentKey(d), title = d.Title, kind = d.Type,
                        text = d.Text, url = d.URL ?? "", language = d.Language.ToString()
                    }).ToArray();
                    reply = new { ok = true, data = documents ?? [] };
                }
                else if (request.Action == "acknowledge")
                {
                    var document = ReviewedDocument(pending, request.DocumentKey);
                    Require(await context.Legal.MarkAsViewed(document));
                    reply = new { ok = true, data = new Receipt(document.Title, document.Type, DocumentKey(document)) };
                }
                else
                {
                    if (pending is { Count: > 0 })
                        throw new RpcFailure("legal_documents_pending");
                    reply = new { ok = true, data = await Dispatch(context, request) };
                }
            }
            finally
            {
                var closed = await context.Shutdown().WaitAsync(TimeSpan.FromSeconds(10));
                if (closed?.Success != true)
                    throw new RpcFailure("shutdown_failed");
            }
        }
        catch (RpcFailure failure)
        {
            reply = new { ok = false, error = failure.Code };
        }
        catch (TimeoutException)
        {
            reply = new { ok = false, error = "timeout" };
        }
        catch (IOException error) when ((error.HResult & 0xffff) is 39 or 112)
        {
            reply = new { ok = false, error = "disk_full" };
        }
        catch (Exception)
        {
            reply = new { ok = false, error = "sdk_failure" };
        }
        output.WriteLine(JsonSerializer.Serialize(reply, JsonOptions));
        return 0;
    }

    private static string DocumentKey(LegalDocument document) =>
        Convert.ToHexString(SHA256.HashData(JsonSerializer.SerializeToUtf8Bytes(document)));

    private static LegalDocument ReviewedDocument(List<LegalDocument>? pending, string? key)
    {
        var matches = pending?.Where(d => DocumentKey(d) == key).ToArray();
        if (matches is not { Length: 1 } || string.IsNullOrWhiteSpace(matches[0].Text))
            throw new RpcFailure("document_changed");
        return matches[0];
    }

    private static async Task<object> Dispatch(IContext context, Request request)
    {
        var mods = context.Mods;
        switch (request.Action)
        {
            case "list":
                var lists = await mods.ListAllPlaysets(includeOnline: true);
                Require(lists);
                if (lists.Error is not null)
                    throw new RpcFailure(CloudListError(lists.Error));
                return lists.AllPlaysets.Where(set => set.PlaysetId > 0).Select(set =>
                    new { id = set.PlaysetId, name = set.Name, count = set.ModsCount }).ToArray();
            case "create_playset":
                if (request.PlaysetName is not { Length: > 0 and <= 100 } name
                    || string.IsNullOrWhiteSpace(name) || name.Any(char.IsControl))
                    throw new RpcFailure("invalid_request");
                var created = await mods.CreatePlayset(name);
                Require(created);
                if (created.PlaysetId <= 0 || created.Name != name)
                    throw new RpcFailure("playset_creation_unconfirmed");
                return created.PlaysetId;
            case "members":
                CheckPlayset(request);
                return await ReadMembers(context, request.PlaysetId, online: true);
            case "download":
                CheckMod(request);
                // Downstream imports and repairs the explicitly selected
                // playset in the isolated SDK root via the official downloader.
                Require(await mods.SyncPlayset(request.PlaysetId, SyncDirection.Downstream));
                return InstalledPath(await mods.ListModsInPlayset(
                    request.PlaysetId, limit: 1000, page: 1, includeOnline: false), request);
            case "subscribe":
                CheckMod(request);
                Require(await mods.SyncPlayset(request.PlaysetId, SyncDirection.Downstream));
                var subscribed = await mods.Subscribe(request.ModId, request.PlaysetId, request.Version);
                Require(subscribed);
                if (subscribed.PlaysetId != request.PlaysetId ||
                    subscribed.ModsSubscribedStatus?.Any(status => !status.IsSubscribed) == true)
                    throw new RpcFailure("subscribe_unconfirmed");
                return InstalledPath(await mods.ListModsInPlayset(
                    request.PlaysetId, limit: 1000, page: 1, includeOnline: false), request);
            case "unsubscribe":
                CheckMod(request);
                Require(await mods.SyncPlayset(request.PlaysetId, SyncDirection.Downstream));
                Require(await mods.Unsubscribe(request.ModId, request.PlaysetId));
                return true;
            case "set_enabled":
                CheckMod(request);
                if (request.Enabled is null)
                    throw new RpcFailure("invalid_request");
                Require(await mods.SyncPlayset(request.PlaysetId, SyncDirection.Downstream));
                Require(request.Enabled.Value
                    ? await mods.Enable(request.ModId, request.PlaysetId)
                    : await mods.Disable(request.ModId, request.PlaysetId));
                return true;
            case "set_order":
                CheckPlayset(request);
                if (request.Order is not { Length: > 0 and <= 1000 } order || order.Any(id => id <= 0)
                    || order.Length != order.Distinct().Count())
                    throw new RpcFailure("invalid_request");
                Require(await mods.SyncPlayset(request.PlaysetId, SyncDirection.Downstream));
                var installed = await ReadMembers(context, request.PlaysetId, online: false);
                if (installed.Length != order.Length || !installed.Select(mod => mod.Id).ToHashSet().SetEquals(order))
                    throw new RpcFailure("playset_changed");
                var members = installed.ToDictionary(mod => mod.Id);
                Require(await mods.SetLoadOrder(order.Select((id, index) => new ModLoadOrder
                {
                    Mod = new Mod { Id = id, Version = members[id].Version },
                    LoadOrder = index
                }).ToList(), request.PlaysetId));
                return true;
            default:
                throw new RpcFailure("invalid_request");
        }
    }

    private static async Task<Member[]> ReadMembers(IContext context, int playset, bool online)
    {
        var ids = new HashSet<int>();
        var rows = new List<Member>();
        const int size = 100;
        for (var page = 1; page <= 10; page++)
        {
            var reply = await context.Mods.ListModsInPlayset(playset, size, page, includeOnline: online);
            Require(reply);
            if (reply.Mods is null || reply.TotalCount > size * 10)
                throw new RpcFailure("incomplete_readback");
            foreach (var mod in reply.Mods.OfType<PlaysetSubscribedMod>())
            {
                if (mod.Id <= 0 || !ids.Add(mod.Id))
                    throw new RpcFailure("incomplete_readback");
                rows.Add(new Member(mod.Id, mod.IsEnabled, mod.Version, mod.LoadOrder, mod.DisplayName));
            }
            if (reply.TotalCount <= page * size)
                return rows.OrderBy(row => row.Order).ToArray();
            if (reply.Mods.Count != size)
                throw new RpcFailure("incomplete_readback");
        }
        throw new RpcFailure("incomplete_readback");
    }

    private static object InstalledPath(PDX.SDK.Contracts.Service.Mods.Result.ListModsInPlaysetResult reply, Request request)
    {
        Require(reply);
        var mod = reply.Mods?.OfType<PlaysetSubscribedMod>().SingleOrDefault(mod => mod.Id == request.ModId);
        if (mod?.LocalData is null || string.IsNullOrWhiteSpace(mod.LocalData.FolderAbsolutePath)
            || (!string.IsNullOrEmpty(request.Version) && mod.Version != request.Version))
            throw new RpcFailure("installed_content_unconfirmed");
        return new { path = mod.LocalData.FolderAbsolutePath, version = mod.Version };
    }

    private static void CheckPlayset(Request request)
    {
        if (request.PlaysetId <= 0)
            throw new RpcFailure("invalid_playset");
    }

    private static void CheckMod(Request request)
    {
        CheckPlayset(request);
        if (request.ModId <= 0 || request.Version is { Length: > 0 } version
            && (version.Length > 12 || !version.All(char.IsAsciiDigit)))
            throw new RpcFailure("invalid_mod");
    }

    private static bool ValidGame(string game) =>
        game.Length is > 0 and <= 64 && game.All(ch => char.IsAsciiLetterOrDigit(ch) || ch == '_');

    private static string CloudListError(Error error)
    {
        // ListAllPlaysets wraps upstream errors as Mods.UnableToComplete.
        // Preserve only the known error category and never expose the raw response.
        if (!string.IsNullOrEmpty(error.Raw))
        {
            try
            {
                using var document = JsonDocument.Parse(error.Raw);
                var body = document.RootElement;
                if (body.ValueKind == JsonValueKind.Object
                    && body.TryGetProperty("result", out var result)
                    && result.ValueKind == JsonValueKind.Object)
                    body = result;
                if (body.ValueKind == JsonValueKind.Object
                    && body.TryGetProperty("error", out var upstream)
                    && upstream.ValueKind == JsonValueKind.Object
                    && upstream.TryGetProperty("category", out var category)
                    && category.ValueKind == JsonValueKind.String
                    && category.GetString() == "forbidden")
                    return "forbidden";
            }
            catch (JsonException) { }
        }
        return "cloud_list_unavailable";
    }

    private static void Require(Result? result)
    {
        if (result?.Success != true)
            throw new RpcFailure(result?.Error?.Category switch
            {
                PDX.SDK.Contracts.Enums.Errors.BaseCategory.Forbidden => "forbidden",
                PDX.SDK.Contracts.Enums.Errors.BaseCategory.NotAuthorized => "account_unverified",
                PDX.SDK.Contracts.Enums.Errors.BaseCategory.NotFound => "not_found",
                _ => "sdk_rejected"
            });
    }

    public static int CheckPrivateIo(string root)
    {
        var sample = new LegalDocument { Title = "example", Type = "eula", Text = "first" };
        var key = DocumentKey(sample);
        if (ReviewedDocument([sample], key) != sample)
            return 1;
        sample.Text = "changed";
        try
        {
            ReviewedDocument([sample], key);
            return 1;
        }
        catch (RpcFailure failure) when (failure.Code == "document_changed") { }
        Directory.CreateDirectory(root);
        using var disk = new PrivateDiskIo(root);
        var path = Path.Combine(root, "database.json");
        if (disk.FindSubdirectoriesRecursive(root, "missing").Count != 0)
            return 1;
        using (var stream = disk.CreateFileStream(path, FileMode.Create, FileAccess.Write, FileShare.None))
            stream.Write("synthetic state"u8);
        var value = disk.SnapshotSession();
        try
        {
            if (File.Exists(path) || value is null || !value.AsSpan().SequenceEqual("synthetic state"u8))
                return 1;
            using (var reader = disk.CreateFileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read))
            {
                using var copy = new MemoryStream();
                reader.CopyTo(copy);
                if (!copy.ToArray().AsSpan().SequenceEqual("synthetic state"u8))
                    return 1;
            }
            try
            {
                disk.CopyFile(path, Path.Combine(root, "copy.json"));
                return 1;
            }
            catch (IOException) { }
            disk.Delete(path);
            return disk.PathExists(path) || Directory.EnumerateFileSystemEntries(root).Any() ? 1 : 0;
        }
        finally
        {
            if (value is not null)
                CryptographicOperations.ZeroMemory(value);
        }
    }

    private sealed class RpcFailure(string code) : Exception
    {
        public string Code => code;
    }

    private sealed class QuietLogger : ILogger
    {
        public void Log(string msg, LogLevel logLevel = LogLevel.L1_Debug, FlowData? flowData = null) { }
    }
}
