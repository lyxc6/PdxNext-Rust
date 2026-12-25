using System.Security.Cryptography;
using System.Text.Json;
using System.Diagnostics;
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

    internal sealed record Request(string Action, string AccountId, string SessionToken, int PlaysetId,
        int ModId, string? Version, bool? Enabled, int[]? Order, string? DocumentKey,
        Receipt[]? Receipts, string? PlaysetName, int ThreadId, int Page, int Limit, string? Message,
        string? UploadRoot, string? FinalName, bool? AllowCreate,
        SdkPlaysetUpload.UploadItem[]? UploadItems,
        string? Creator, string? Description, string? SourceName, string? SourceVersion)
    {
        [System.Text.Json.Serialization.JsonExtensionData]
        public Dictionary<string, JsonElement> Payload { get; init; } = [];
    }
    internal sealed record Receipt(string Title, string Kind, string Key);
    internal sealed record Member(int Id, bool Enabled, string? Version, int Order, string Name);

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
            if (request.Action == SdkPublishing.Action)
                SdkPublishing.ValidateEnvelope(
                    JsonSerializer.SerializeToElement(request.Payload, JsonOptions), request.UploadRoot);
            var root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(suppliedRoot));
            if (Path.GetPathRoot(root) == root)
                throw new RpcFailure("invalid_root");
            Directory.CreateDirectory(root);
            using var disk = new PrivateDiskIo(root, preserveDownloadArchives: true);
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
                    reply = new { ok = true, data = await Dispatch(context, request, disk) };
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

    private static async Task<object> Dispatch(IContext context, Request request, PrivateDiskIo disk)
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
                    .Select(set => new {
                        id = NumericId(set.Id),
                        name = set.Name ?? "",
                        count = set.ModsCount,
                        version = set.Version ?? "",
                        latestPublicVersion = set.LatestPublicVersion ?? "",
                        state = set.State.ToString(),
                        ownership = set.Ownership.ToString(),
                        description = set.Description ?? "",
                        author = set.Author ?? "",
                    }).ToArray();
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
                return await Download(context, subscribedMod, disk);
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
            case SdkPublishing.Action:
                return await SdkPublishing.DispatchAsync(
                    context,
                    JsonSerializer.Deserialize<SdkPublishing.Request>(
                        JsonSerializer.Serialize(request.Payload, JsonOptions), JsonOptions)
                    ?? throw new RpcFailure("invalid_request"),
                    request.UploadRoot);
            case "upload_apply":
                return await SdkPlaysetUpload.Apply(context, request);
            case "rename_playset":
                return await SdkPlaysetManage.Rename(context, request);
            case "delete_playset":
                return await SdkPlaysetManage.Delete(context, request);
            case "share_playset":
                return await SdkPlaysetManage.Share(context, request);
            case "import_playset":
                return await SdkPlaysetManage.Import(context, request);
            case "shared_by_creator":
                return await SdkPlaysetManage.SharedByCreator(context, request);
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

    internal static async Task<Member[]> ReadMembers(IContext context, string playset, bool online)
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

    private static async Task CheckDownloadStop(IContext context, string? stopFile)
    {
        if (stopFile is null || !File.Exists(stopFile))
            return;
        await context.Mods.PauseDownloads().WaitAsync(TimeSpan.FromSeconds(5));
        throw new RpcFailure("paused");
    }

    private static async Task<object> Download(IContext context, PdxModBase mod, PrivateDiskIo disk)
    {
        var stopFile = Environment.GetEnvironmentVariable("PDXNEXT_PARADOX_DOWNLOAD_STOP_FILE");
        int[] reconnectDelays = [2, 5, 10];
        var reconnects = 0;
        var restartedArchive = false;
        while (true)
        {
            await CheckDownloadStop(context, stopFile);
            if (LocalDownload(context, mod) is { } installed)
                return installed;
            try
            {
                disk.BeginDownloadAttempt();
                // The SDK reopens this version's partial archive in the same staging root.
                // Its manifest and integrity checks still gate installation.
                Require(await context.Mods.RetryDownload(mod));
                await CheckDownloadStop(context, stopFile);
                await context.Mods.ResumeDownloads();
                return await InstalledPath(context, mod, stopFile);
            }
            catch (RpcFailure failure) when (failure.Code == "archive_invalid" && !restartedArchive)
            {
                await CheckDownloadStop(context, stopFile);
                if (!disk.DiscardResumedArchive())
                    throw;
                restartedArchive = true;
            }
            catch (RpcFailure failure) when (failure.Code == "network_interrupted" && reconnects < reconnectDelays.Length)
            {
                Console.Error.WriteLine("pdxnext-transfer reconnect");
                var delay = Stopwatch.StartNew();
                var wait = TimeSpan.FromSeconds(reconnectDelays[reconnects++]);
                while (delay.Elapsed < wait)
                {
                    await CheckDownloadStop(context, stopFile);
                    await Task.Delay(200);
                }
                Console.Error.WriteLine("pdxnext-transfer end");
            }
        }
    }

    private static object? LocalDownload(IContext context, PdxModBase mod)
    {
        var installed = context.Mods.GetLocalModData(mod);
        if (installed?.LocalData is { FolderAbsolutePath.Length: > 0 } local && installed.Version == mod.Version
            && Directory.Exists(local.FolderAbsolutePath))
            return new { path = local.FolderAbsolutePath, version = installed.Version };
        return null;
    }

    private static async Task<object> InstalledPath(IContext context, PdxModBase mod, string? stopFile)
    {
        var transferring = false;
        var idle = Stopwatch.StartNew();
        (ModDownloadStage Stage, ulong Bytes, float StageProgress)? lastProgress = null;
        var lastSample = TimeSpan.Zero;
        var elapsed = Stopwatch.StartNew();
        while (idle.Elapsed < TimeSpan.FromSeconds(90))
        {
            await CheckDownloadStop(context, stopFile);
            if (LocalDownload(context, mod) is { } installed)
                return installed;
            if (context.Mods.TryGetDownloadStatus(mod, out var status))
            {
                if (status.Stage is ModDownloadStage.Failed or ModDownloadStage.Canceled)
                    throw new RpcFailure(ErrorCode(status.Error));
                var progress = (status.Stage, status.DownloadedBytes, status.StageProgress);
                if (progress != lastProgress)
                {
                    lastProgress = progress;
                    idle.Restart();
                }
                if (status.Stage == ModDownloadStage.Downloading)
                {
                    if (!transferring || elapsed.Elapsed - lastSample >= TimeSpan.FromSeconds(1))
                    {
                        Console.Error.WriteLine(FormattableString.Invariant(
                            $"pdxnext-transfer {status.DownloadedBytes} {status.TotalBytesToDownload}"));
                        transferring = true;
                        lastSample = elapsed.Elapsed;
                    }
                }
                else if (transferring)
                {
                    Console.Error.WriteLine("pdxnext-transfer end");
                    transferring = false;
                }
            }
            await Task.Delay(200);
        }
        await context.Mods.PauseDownloads().WaitAsync(TimeSpan.FromSeconds(5));
        await CheckDownloadStop(context, stopFile);
        throw new RpcFailure("network_interrupted");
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

    internal static string ErrorCode(IError? error)
    {
        if (error?.Code == IOErrorCode.DiskFull)
            return "disk_full";
        if (error?.Code == NetworkErrorCode.NetworkError)
            return "network_interrupted";
        if (error?.Code == IOErrorCode.IOError && error.Message.Contains("did not pass the integrity check", StringComparison.Ordinal))
            return "archive_invalid";
        if (error is IBackendError backend)
            return backend.StatusCode switch
            {
                416 => "archive_invalid",
                408 or 429 or 500 or 502 or 503 or 504 => "network_interrupted",
                _ => backend.Category switch
            {
                BaseCategory.Forbidden => "forbidden",
                BaseCategory.NotAuthorized => "account_unverified",
                BaseCategory.NotFound => "not_found",
                _ => "sdk_rejected"
                }
            };
        return error?.Code == ModErrorCode.ModNotFound || error?.Code == ModErrorCode.PlaysetNotFound
            ? "not_found" : "sdk_rejected";
    }

    internal static void Require(IResult? result)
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

    internal sealed class RpcFailure(string code) : Exception
    {
        public string Code => code;
    }

    private sealed class QuietLogger : ILogger
    {
        public void Log(string msg, LogLevel logLevel) { }
    }
}
