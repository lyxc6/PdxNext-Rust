using System.Globalization;
using System.Text.Json;
using System.Text.Json.Serialization;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Errors;
using PDX.SDK.Contracts.Results;
using PDX.SDK.Contracts.Service.Mods;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Events;
using PDX.SDK.Contracts.Service.Mods.Interfaces;
using PDX.SDK.Contracts.Service.Mods.Models;

internal static class SdkPublishing
{
    internal const string Action = "publish";
    private static readonly JsonSerializerOptions JsonOptions = new(JsonSerializerDefaults.Web);
    internal sealed record Request(Payload Publish);

    internal sealed record Payload(
        string WipGuid,
        string ContentPath,
        string Title,
        string Description,
        string RecommendedGameVersion,
        string UserModVersion,
        int? ModId,
        string[] Tags,
        string ThumbnailFile,
        string[] ScreenshotFiles,
        PublishDependency[] Dependencies,
        string Changelog);

    internal sealed record PublishDependency(
        string Kind, int? Id, string DisplayName, string Version);

    private sealed record Outcome(
        string ModId, string UserModVersion, string? ModVersion, bool Created, string State);

    public static void ValidateEnvelope(JsonElement payload, string? sdkRoot)
    {
        try
        {
            var envelope = payload.ValueKind is JsonValueKind.Null or JsonValueKind.Undefined
                ? null
                : payload.Deserialize<Request>(JsonOptions);
            if (envelope is null) throw new PublishFailure("invalid_request");
            Validate(envelope.Publish);
            if (sdkRoot is null || !Path.IsPathFullyQualified(sdkRoot))
                throw new PublishFailure("invalid_request");
        }
        catch (JsonException)
        {
            throw new SdkRpc.RpcFailure("invalid_request");
        }
        catch (PublishFailure failure)
        {
            throw new SdkRpc.RpcFailure(failure.Code);
        }
    }

    public static async Task<object> DispatchAsync(IContext context, Request envelope, string? sdkRoot)
    {
        var request = envelope.Publish;
        try
        {
            Validate(request);
            if (sdkRoot is null || !Path.IsPathFullyQualified(sdkRoot))
                throw new PublishFailure("invalid_request");
        }
        catch (PublishFailure failure)
        {
            throw new SdkRpc.RpcFailure(failure.Code);
        }
        Directory.CreateDirectory(sdkRoot);
        var lastStage = "";
        var lastPercent = -1;
        var lastBytes = ulong.MaxValue;
        void Emit(string stage, int percent, ulong? done = null, ulong? total = null)
        {
            if (stage == lastStage && percent == lastPercent && done == lastBytes) return;
            lastStage = stage;
            lastPercent = percent;
            lastBytes = done ?? ulong.MaxValue;
            Report(stage, percent, done, total);
        }

        var publishing = context.Mods.Publishing;
        void Observe(Guid id, IModUploadStatus status)
        {
            var stage = status.Stage switch
            {
                ModUploadStage.Pending => "pending",
                ModUploadStage.Starting => "starting",
                ModUploadStage.Packaging => "packaging",
                ModUploadStage.Uploading => "uploading",
                ModUploadStage.Processing => "processing",
                ModUploadStage.Completed => "processing",
                ModUploadStage.Canceled => "failed",
                ModUploadStage.Failed => "failed",
                _ => "pending"
            };
            var total = status.TotalBytesToUpload;
            var done = status.UploadedBytes;
            var percent = total > 0
                ? (int)Math.Clamp(100UL * done / total, 0UL, 99UL)
                : (int)Math.Clamp(status.TotalProgress * 100f, 0f, 99f);
            Emit(stage, percent, total > 0 ? done : null, total > 0 ? total : null);
        }
        publishing.UploadStatusChanged += Observe;
        publishing.UploadProgressChanged += Observe;
        try
        {
            IModStagingDataBuilder staging;
            if (request.ModId is int modId)
            {
                staging = await publishing.GetModStagingDataFromExistingMod(
                    modId.ToString(CultureInfo.InvariantCulture), null, ModPlatform.Windows)
                    .WaitAsync(TimeSpan.FromSeconds(30));
            }
            else
            {
                staging = await publishing.GetModStagingDataFromScratch()
                    .WaitAsync(TimeSpan.FromSeconds(30));
            }
            if (request.ModId is int updatedId &&
                !string.Equals(staging.Id, updatedId.ToString(CultureInfo.InvariantCulture), StringComparison.Ordinal))
                throw new PublishFailure("publish_unconfirmed");
            staging.WithContentFolder(request.ContentPath);
            if (request.ModId is null || File.Exists(AssetCandidate(request.ContentPath, request.ThumbnailFile)))
                staging.WithThumbnail(AssetPath(request.ContentPath, request.ThumbnailFile));
            if (request.ModId is null)
                staging.WithScreenshots(request.ScreenshotFiles.Select(name => AssetPath(request.ContentPath, name)));
            else if (request.ScreenshotFiles.Length > 0)
                staging.WithScreenshots(request.ScreenshotFiles.Select(name => AssetPath(request.ContentPath, name)));
            var existingDependencies = staging.MetaData?.Dependencies;
            var existingTags = staging.MetaData?.Tags ?? [];
            var existingForumLinks = staging.MetaData?.ForumLinks;
            var existingExternalLinks = staging.MetaData?.ExternalLinks;
            staging.WithModMetaData(meta =>
                {
                    meta.WithOperatingSystem(ModPlatform.Windows)
                        .WithDisplayName(request.Title)
                        .WithShortDescription(Shorten(request.Description, 240))
                        .WithLongDescription(request.Description)
                        .WithRecommendedGameVersion(request.RecommendedGameVersion)
                        .WithUserModVersion(request.UserModVersion)
                        .WithChangelog(request.Changelog)
                        .WithTags(request.Tags.Length > 0 ? request.Tags : existingTags)
                        .WithDependencies(request.ModId is null
                            ? request.Dependencies.Select(ToDependency).ToArray()
                            : MergeDependencies(existingDependencies, request.Dependencies))
                        .WithForumLinks(existingForumLinks ?? Array.Empty<string>())
                        .WithExternalLinks(existingExternalLinks ?? Array.Empty<ExternalLink>());
                });
            Emit("prepared", 1);
            var result = await publishing.PublishMod(staging)
                .WaitAsync(TimeSpan.FromSeconds(3600));
            try
            {
                Require(result);
            }
            catch (PublishFailure failure)
            {
                throw new SdkRpc.RpcFailure(failure.Code);
            }
            if (string.IsNullOrWhiteSpace(result.ModId)
                || string.IsNullOrWhiteSpace(result.UserModVersion)
                || result.State == ModState.Publishing)
                throw new PublishFailure("publish_unconfirmed");
            if (request.ModId is int expected && result.ModId !=
                expected.ToString(CultureInfo.InvariantCulture))
                throw new PublishFailure("publish_unconfirmed");
            Emit("confirmed", 100);
            return new Outcome(result.ModId, result.UserModVersion, result.ModVersion,
                request.ModId is null, result.State.ToString());
        }
        catch (PublishFailure failure)
        {
            throw new SdkRpc.RpcFailure(failure.Code);
        }
        finally
        {
            publishing.UploadStatusChanged -= Observe;
            publishing.UploadProgressChanged -= Observe;
        }
    }

    private static string AssetPath(string contentPath, string name)
    {
        CheckLeaf(name);
        var metadata = Path.Combine(contentPath, ".metadata", name);
        if (File.Exists(metadata)) return metadata;
        var direct = Path.Combine(contentPath, name);
        if (File.Exists(direct)) return direct;
        var attachment = Path.Combine(contentPath, "_attachments", name);
        if (File.Exists(attachment)) return attachment;
        throw new PublishFailure("asset_missing");
    }

    private static string AssetCandidate(string contentPath, string name)
    {
        CheckLeaf(name);
        foreach (var directory in new[] { ".metadata", "", "_attachments" })
        {
            var path = directory.Length == 0
                ? Path.Combine(contentPath, name)
                : Path.Combine(contentPath, directory, name);
            if (File.Exists(path)) return path;
        }
        return Path.Combine(contentPath, name);
    }

    private static void Validate(Payload request)
    {
        if (request is null) throw new PublishFailure("invalid_request");
        if (request.WipGuid is not { Length: 8 and <= 80 } ||
            !request.WipGuid.All(ch => char.IsAsciiLetterOrDigit(ch) || ch is '-' or '_') ||
            string.IsNullOrWhiteSpace(request.Title) || request.Title.Length > 160 ||
            string.IsNullOrWhiteSpace(request.Description) || request.Description.Length > 20_000 ||
            string.IsNullOrWhiteSpace(request.UserModVersion) || request.UserModVersion.Length > 64 ||
            request.RecommendedGameVersion is null || request.RecommendedGameVersion.Length > 64 ||
            string.IsNullOrWhiteSpace(request.ThumbnailFile) ||
            request.ScreenshotFiles is null || request.ScreenshotFiles.Length > 8 ||
            request.Tags is null || request.Tags.Length > 32 ||
            request.Dependencies is null || request.Dependencies.Length > 32 ||
            request.Changelog is null || request.Changelog.Length > 20_000 ||
            request.ModId is <= 0 || !Path.IsPathFullyQualified(request.ContentPath))
            throw new PublishFailure("invalid_request");
        CheckLeaf(request.ThumbnailFile);
        foreach (var name in request.ScreenshotFiles) CheckLeaf(name);
        foreach (var dependency in request.Dependencies)
        {
            if (dependency is null ||
                string.IsNullOrWhiteSpace(dependency.DisplayName) || dependency.DisplayName.Length > 160 ||
                dependency.Version is { Length: > 64 } ||
                dependency.Id is <= 0 ||
                dependency.Kind is not ("mod" or "dlc") ||
                (dependency.Kind == "mod" && dependency.Id is null) ||
                (dependency.Kind == "dlc" && dependency.Id is null &&
                    string.IsNullOrWhiteSpace(dependency.DisplayName)))
                throw new PublishFailure("invalid_request");
        }
        if (request.ModId is int &&
            (string.IsNullOrWhiteSpace(request.Changelog) ||
                string.IsNullOrWhiteSpace(request.RecommendedGameVersion) ||
                request.Tags.Length == 0))
            throw new PublishFailure("invalid_request");
    }

    private static void CheckLeaf(string name)
    {
        if (string.IsNullOrWhiteSpace(name) || name != Path.GetFileName(name) ||
            name is "." or ".." || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            throw new PublishFailure("invalid_request");
    }

    private static string Shorten(string value, int limit)
    {
        if (value.Length <= limit) return value;
        var length = limit;
        if (char.IsHighSurrogate(value[length - 1])) length--;
        return value[..length];
    }

    private static ModDependency[] MergeDependencies(
        ModDependency[]? existing, PublishDependency[] requested)
    {
        var merged = existing?.ToList() ?? [];
        foreach (var dependency in requested.Select(ToDependency))
        {
            var index = merged.FindIndex(current =>
                current.Type == dependency.Type && current.Id == dependency.Id);
            if (index >= 0) merged[index] = dependency;
            else merged.Add(dependency);
        }
        return merged.ToArray();
    }

    private static ModDependency ToDependency(PublishDependency dependency)
    {
        if (string.IsNullOrWhiteSpace(dependency.DisplayName) || dependency.DisplayName.Length > 160)
            throw new PublishFailure("invalid_request");
        if (dependency.Id is <= 0)
            throw new PublishFailure("invalid_request");
        return dependency.Kind switch
        {
            "mod" when dependency.Id is int id => new ModDependency(
                DependencyType.Mod, id.ToString(CultureInfo.InvariantCulture), dependency.DisplayName)
                { Version = string.IsNullOrWhiteSpace(dependency.Version) ? null : dependency.Version },
            "dlc" when dependency.Id is int id => new ModDependency(
                DependencyType.Dlc, id.ToString(CultureInfo.InvariantCulture), dependency.DisplayName)
                { Version = string.IsNullOrWhiteSpace(dependency.Version) ? null : dependency.Version },
            "dlc" when dependency.Id is null => new ModDependency(
                DependencyType.Dlc, dependency.DisplayName.Trim(), dependency.DisplayName)
                { Version = string.IsNullOrWhiteSpace(dependency.Version) ? null : dependency.Version },
            _ => throw new PublishFailure("invalid_request")
        };
    }

    private static void Report(string stage, int fraction, ulong? processed, ulong? total)
    {
        Console.Error.WriteLine(FormattableString.Invariant(
            $"pdxnext-publish {stage} {Math.Clamp(fraction, 0, 100)} {processed?.ToString(CultureInfo.InvariantCulture) ?? "-"} {total?.ToString(CultureInfo.InvariantCulture) ?? "-"}"));
    }

    private static void Require<T>(IResult<T>? result) where T : ErrorCode
    {
        if (result is not null && result.Success && result.Error is null) return;
        throw new PublishFailure(ErrorCode((result as IResult)?.Error));
    }

    private static string ErrorCode(IError? error)
    {
        if (error is null) return "sdk_rejected";
        if (error.Code == IOErrorCode.DiskFull) return "disk_full";
        if (error.Code == NetworkErrorCode.NetworkError) return "network_interrupted";
        if (error.Code == ModErrorCode.ModNotFound) return "not_found";
        if (error.Code == ModPublishingErrorCode.NoSocialProfile) return "profile_missing";
        if (error.Type.ToString().Contains("Forbidden", StringComparison.OrdinalIgnoreCase)) return "forbidden";
        if (error.Type.ToString().Contains("Authorized", StringComparison.OrdinalIgnoreCase)) return "account_unverified";
        return "sdk_rejected";
    }

    private sealed class PublishFailure(string code) : Exception
    {
        public string Code => code;
    }
}

