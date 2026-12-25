using System.Security.Cryptography;
using System.Text.Json;
using PDX.SDK;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Configuration;
using PDX.SDK.Contracts.Credential;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Enums.Errors;
using PDX.SDK.Contracts.Errors;
using PDX.SDK.Contracts.Logging;
using PDX.SDK.Contracts.Results;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Models;
using PDX.SDK.Contracts.Service.Mods.Results;
using LegalDocument = PDX.SDK.Contracts.Service.Legal.Models.Document;

internal static class SdkRpc
{
    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web);

    private sealed record Request(string Action, string AccountId, string SessionToken, int PlaysetId,
        int ModId, string? Version, bool? Enabled, int[]? Order, string? DocumentKey,
        Receipt[]? Receipts, string? PlaysetName, int ThreadId, int Page, int Limit, string? Message);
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
            // Check prior explicit confirmations against the current document contents.
            var receipts = request.Receipts ?? [];
            var config = new Config
            {
                Environment = BackendEnvironment.Live,
                Ecosystem = Ecosystem.Steam,
                DiskIORoot = root,
                DiskIOHandler = disk,
                Logger = new QuietLogger(),
                Telemetry = new TelemetryConfig { UserIdType = "steam", StandardTelemetryEnabled = false,
                    UnityEventTelemetryEnable = false }
            };
            config.Mods.RootPath = Path.Combine(root, "mods");
            var created = await Context.Create(Platform.Windows, game, config)
                .WaitAsync(TimeSpan.FromSeconds(15));
            var context = created.Context ?? throw new RpcFailure("sdk_failure");
            try
            {
                var login = await context.Account.Login(new SessionToken(request.SessionToken))
                    .WaitAsync(TimeSpan.FromSeconds(20));
                if (!login.Success || login.UserId != request.AccountId)
                    throw new RpcFailure("account_unverified");
                var pending = (login.LegalDocuments ?? []).Where(doc => !receipts.Any(receipt =>
                    receipt.Title == doc.Title && receipt.Kind == doc.Type && receipt.Key == DocumentKey(doc))).ToList();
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
        var playset = request.PlaysetId.ToString(System.Globalization.CultureInfo.InvariantCulture);
        var modId = request.ModId.ToString(System.Globalization.CultureInfo.InvariantCulture);
        switch (request.Action)
        {
            case "forum_read":
                CheckForum(request);
                if (request.Page is < 1 or > 10000 || request.Limit is < 1 or > 50)
                    throw new RpcFailure("invalid_request");
                var discussion = await mods.GetForumThread(modId, request.Version!,
                    request.ThreadId, request.Page, request.Limit);
                Require(discussion);
                return new { posts = (discussion.Posts ?? []).Select(ForumPostData).ToArray(),
                    count = discussion.Count, canPost = discussion.CanPost };
            case "forum_post":
                CheckForum(request);
                if (request.Message is not { Length: > 0 and <= 10000 } message || string.IsNullOrWhiteSpace(message))
                    throw new RpcFailure("invalid_request");
                var permission = await mods.GetForumThread(modId, request.Version!, request.ThreadId, 1, 1);
                Require(permission);
                if (!permission.CanPost)
                    throw new RpcFailure("forum_post_forbidden");
                var posted = await mods.CreateForumPost(modId, request.Version!, request.ThreadId, message);
                Require(posted);
                if (posted.Post is not { PostId: > 0 } post)
                    throw new RpcFailure("forum_post_unconfirmed");
                return ForumPostData(post);
            case "list":
                var lists = await mods.ListAllPlaysets(includeOnline: true, includeShared: false);
                Require(lists);
                return lists.AllPlaysets.Where(set => set.Ownership == PlaysetOwnership.OwnedByCurrentUser)
                    .Select(set => new { id = NumericId(set.Id), name = set.Name, count = set.ModsCount }).ToArray();
            case "create_playset":
                if (request.PlaysetName is not { Length: > 0 and <= 100 } name
                    || string.IsNullOrWhiteSpace(name) || name.Any(char.IsControl))
                    throw new RpcFailure("invalid_request");
                var created = await mods.CreatePlayset(name);
                Require(created);
                if (created.Name != name)
                    throw new RpcFailure("playset_creation_unconfirmed");
                return NumericId(created.Id);
            case "members":
                CheckPlayset(request);
                return await ReadMembers(context, playset, online: true);
            case "download":
                CheckMod(request);
                var subscribed = (await ReadMembers(context, playset, online: true)).SingleOrDefault(row => row.Id == request.ModId);
                if (subscribed is null || string.IsNullOrEmpty(subscribed.Version)
                    || (request.Version is not null && subscribed.Version != request.Version))
                    throw new RpcFailure("not_found");
                var subscribedMod = new PdxModBase(modId, subscribed.Version);
                Require(await mods.RetryDownload(subscribedMod));
                return await InstalledPath(context, subscribedMod);
            case "subscribe":
                CheckMod(request);
                await PrepareMutation(context);
                var result = await mods.Subscribe(modId, playset, request.Version);
                Require(result);
                var affected = result.AffectedMods.SingleOrDefault(mod => mod.Id == modId);
                if (result.Playset?.Id != playset || affected is null || string.IsNullOrEmpty(affected.Version))
                    throw new RpcFailure("subscribe_unconfirmed");
                // The caller downloads the confirmed member in a fresh context so
                // other downloads queued by downstream sync stay paused.
                return true;
            case "unsubscribe":
                CheckMod(request);
                await PrepareMutation(context);
                Require(await mods.Unsubscribe(modId, playset));
                return true;
            case "set_enabled":
                CheckMod(request);
                if (request.Enabled is null)
                    throw new RpcFailure("invalid_request");
                await PrepareMutation(context);
                Require(request.Enabled.Value
                    ? await mods.Enable(modId, playset)
                    : await mods.Disable(modId, playset));
                return true;
            case "set_order":
                CheckPlayset(request);
                if (request.Order is not { Length: > 0 and <= 1000 } order || order.Any(id => id <= 0)
                    || order.Length != order.Distinct().Count())
                    throw new RpcFailure("invalid_request");
                await PrepareMutation(context);
                var installed = await ReadMembers(context, playset, online: false);
                if (installed.Length != order.Length || !installed.Select(mod => mod.Id).ToHashSet().SetEquals(order))
                    throw new RpcFailure("playset_changed");
                var members = installed.ToDictionary(mod => mod.Id);
                Require(await mods.SetLoadOrder(order.Select((id, index) => new ModLoadOrder
                {
                    Mod = new PdxModBase(id.ToString(System.Globalization.CultureInfo.InvariantCulture), members[id].Version),
                    LoadOrder = index
                }).ToList(), playset));
                return true;
            default:
                throw new RpcFailure("invalid_request");
        }
    }

    private static void CheckForum(Request request)
    {
        if (request.ModId <= 0 || request.ThreadId <= 0 || request.Version is not { Length: > 0 and <= 64 } version
            || version.Any(c => !char.IsAsciiLetterOrDigit(c) && c is not ('.' or '-' or '_')))
            throw new RpcFailure("invalid_request");
    }

    private static object ForumPostData(ForumPost post) => new
    {
        post.PostId, post.UserId, username = post.Username ?? "", message = post.Message ?? "",
        post.Created, url = post.Url ?? ""
    };

    private static async Task PrepareMutation(IContext context)
    {
        // SDK 2.5 needs cloud playset metadata cached before it can modify a set.
        // Import metadata downstream into the isolated root with downloads paused.
        await context.Mods.PauseDownloads();
        var synced = await context.Mods.Sync(SyncDirection.Downstream);
        Require(synced);
    }

    private static async Task<Member[]> ReadMembers(IContext context, string playset, bool online)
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
            foreach (var mod in reply.Mods)
            {
                var id = NumericId(mod.Id);
                if (!ids.Add(id))
                    throw new RpcFailure("incomplete_readback");
                rows.Add(new Member(id, mod.IsEnabled, mod.Version, mod.LoadOrder, mod.DisplayName));
            }
            if (reply.TotalCount <= page * size)
                return rows.OrderBy(row => row.Order).ToArray();
            if (reply.Mods.Count != size)
                throw new RpcFailure("incomplete_readback");
        }
        throw new RpcFailure("incomplete_readback");
    }

    private static async Task<object> InstalledPath(IContext context, PdxModBase mod)
    {
        for (var attempt = 0; attempt < 225; attempt++)
        {
            var installed = context.Mods.GetLocalModData(mod);
            if (installed?.LocalData is { FolderAbsolutePath.Length: > 0 } local && installed.Version == mod.Version
                && Directory.Exists(local.FolderAbsolutePath))
                return new { path = local.FolderAbsolutePath, version = installed.Version };
            if (context.Mods.TryGetDownloadStatus(mod, out var status) &&
                status.Stage is ModDownloadStage.Failed or ModDownloadStage.Canceled)
                throw new RpcFailure(ErrorCode(status.Error));
            await Task.Delay(TimeSpan.FromSeconds(1));
        }
        throw new RpcFailure("timeout");
    }

    private static int NumericId(string id) =>
        int.TryParse(id, System.Globalization.NumberStyles.None, System.Globalization.CultureInfo.InvariantCulture,
            out var value) && value > 0 ? value : throw new RpcFailure("incomplete_readback");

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

    private static string ErrorCode(IError? error)
    {
        if (error?.Code == IOErrorCode.DiskFull)
            return "disk_full";
        if (error is IBackendError backend)
            return backend.Category switch
            {
                BaseCategory.Forbidden => "forbidden",
                BaseCategory.NotAuthorized => "account_unverified",
                BaseCategory.NotFound => "not_found",
                _ => "sdk_rejected"
            };
        return error?.Code == ModErrorCode.ModNotFound || error?.Code == ModErrorCode.PlaysetNotFound
            ? "not_found" : "sdk_rejected";
    }

    private static void Require(IResult? result)
    {
        if (result?.Success != true || result.Error is not null)
            throw new RpcFailure(ErrorCode(result?.Error));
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
        public void Log(string msg, LogLevel logLevel) { }
    }
}
