using System.Text.Json;
using PDX.SDK;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Configuration;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Models;

if (args is ["--sdk-version"])
{
    Console.WriteLine(SDKVersion.Version);
    return 0;
}

if (args is ["--rpc", var rpcGame, var rpcRoot])
    return await SdkRpc.Run(rpcGame, rpcRoot);

if (args is ["--self-test-io", var ioRoot] && Path.IsPathFullyQualified(ioRoot))
    return SdkRpc.CheckPrivateIo(ioRoot);

if (args.Length != 2 ||
    args[0].Length == 0 || args[0].Any(ch => !char.IsAsciiLetterOrDigit(ch) && ch != '_') ||
    !Path.IsPathFullyQualified(args[1]))
{
    Console.WriteLine("{\"error\":\"invalid_arguments\"}");
    return 2;
}

var output = Console.Out;
Console.SetOut(TextWriter.Null);
var game = args[0];
var root = Path.GetFullPath(args[1]);
IContext? context = null;
var stage = "initialize";
object reply;
var exitCode = 0;
try
{
    Directory.CreateDirectory(root);
    if (Directory.EnumerateFileSystemEntries(root).Any() ||
        Path.GetPathRoot(root) == root ||
        File.GetAttributes(root).HasFlag(FileAttributes.ReparsePoint))
    {
        output.WriteLine("{\"error\":\"probe_requires_empty_directory\"}");
        return 2;
    }

    var config = new Config
    {
        Environment = BackendEnvironment.Live,
        DiskIORoot = root,
        Ecosystem = Ecosystem.Steam,
        Telemetry = new TelemetryConfig { UserIdType = "steam", StandardTelemetryEnabled = false,
            UnityEventTelemetryEnable = false }
    };
    config.Mods.RootPath = Path.Combine(root, "mods");
    var created = await Context.Create(Platform.Windows, game, config).WaitAsync(TimeSpan.FromSeconds(15));
    context = created.Context ?? throw new InvalidOperationException("SDK context unavailable");
    stage = "startup";
    var startup = await context.Account.Startup().WaitAsync(TimeSpan.FromSeconds(15));
    stage = "catalog";
    var result = await context.Mods.Search(new SearchData
    {
        Page = 0,
        PageSize = 2,
        States = [ModState.Published]
    }).WaitAsync(TimeSpan.FromSeconds(15));
    stage = "shutdown";
    var shutdown = await context.Shutdown().WaitAsync(TimeSpan.FromSeconds(10));
    reply = new
    {
        game,
        sdk = SDKVersion.Version,
        signedIn = startup?.IsLoggedIn == true,
        catalog = result?.Success == true,
        catalogError = result?.Error?.Code.ToString(),
        total = result?.TotalCount,
        items = result?.Mods?.Count,
        shutdown = shutdown?.Success == true
    };
    if (result?.Success != true || shutdown?.Success != true)
        exitCode = 1;
}
catch (Exception error)
{
    reply = new { error = stage, kind = error.GetType().Name };
    exitCode = 1;
    if (context is not null && stage != "shutdown")
    {
        try { await context.Shutdown().WaitAsync(TimeSpan.FromSeconds(5)); }
        catch { }
    }
}
output.WriteLine(JsonSerializer.Serialize(reply));
return exitCode;
