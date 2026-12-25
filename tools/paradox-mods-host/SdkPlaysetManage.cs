using System.Diagnostics.CodeAnalysis;
using System.Globalization;
using PDX.SDK;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Models;
using PDX.SDK.Contracts.Service.Mods.Results;

internal static class SdkPlaysetManage
{
    internal sealed record Receipt(int Id, string Name, bool Complete, string? Issue);

    public static async Task<object> Rename(IContext context, SdkRpc.Request request)
    {
        var id = request.PlaysetId;
        var expected = request.SourceName;
        var finalName = request.PlaysetName;
        if (id <= 0 || !ValidName(expected) || !ValidName(finalName) || expected == finalName)
            throw new SdkRpc.RpcFailure("invalid_request");
        var before = await OwnedById(context, id, expected);
        if (before.State != PlaysetState.Private)
            throw new SdkRpc.RpcFailure("playset_not_private");

        // RenamePlayset changes the local cache before its non-throwing remote
        // PATCH and reports Success even when that PATCH failed. Readback is the
        // only truthful confirmation of the remote operation.
        string? issue = null;
        try
        {
            await context.Mods.PauseDownloads();
            var renamed = await context.Mods.Playsets.RenamePlayset(
                id.ToString(CultureInfo.InvariantCulture), finalName);
            if (renamed is not null && !renamed.Success)
                issue = SdkRpc.ErrorCode(renamed.Error);
        }
        catch (Exception error)
        {
            issue = error is SdkRpc.RpcFailure failure ? failure.Code : "sdk_failure";
        }

        for (var attempt = 0; attempt < 2; attempt++)
        {
            var after = await FindExactOwned(context, id, finalName);
            if (after is not null && after.State == PlaysetState.Private)
                return new Receipt(id, finalName, true, null);
            if (attempt == 0)
                await Task.Delay(300);
        }
        throw new SdkRpc.RpcFailure(issue is null or "sdk_failure" ? "playset_rename_unconfirmed" : issue);
    }

    public static async Task<object> Delete(IContext context, SdkRpc.Request request)
    {
        var id = request.PlaysetId;
        var expected = request.SourceName;
        if (id <= 0 || !ValidName(expected))
            throw new SdkRpc.RpcFailure("invalid_request");
        var before = await OwnedById(context, id, expected);
        if (before.State != PlaysetState.Private)
            throw new SdkRpc.RpcFailure("playset_not_private");

        // DeletePlayset removes the local cache first and discards the remote
        // DELETE result. Confirm only by an independent fresh list and never
        // retry a deletion whose response was lost until the list verifies it.
        string? issue = null;
        try
        {
            await context.Mods.PauseDownloads();
            await context.Mods.Playsets.DeletePlayset(
                id.ToString(CultureInfo.InvariantCulture), abortOnLocalFailure: true);
        }
        catch (Exception error)
        {
            issue = error is SdkRpc.RpcFailure failure ? failure.Code : "sdk_failure";
        }
        for (var attempt = 0; attempt < 2; attempt++)
        {
            var sets = await OnlineOwned(context);
            if (sets.All(set => set.Id != id.ToString(CultureInfo.InvariantCulture)))
                return new Receipt(id, expected, true, null);
            if (attempt == 0)
                await Task.Delay(300);
        }
        throw new SdkRpc.RpcFailure(issue is null or "sdk_failure" ? "playset_delete_unconfirmed" : issue);
    }

    public static async Task<object> Share(IContext context, SdkRpc.Request request)
    {
        var id = request.PlaysetId;
        if (id <= 0 || !ValidName(request.PlaysetName) || !ValidDescription(request.Description))
            throw new SdkRpc.RpcFailure("invalid_request");
        var before = await OwnedById(context, id, request.PlaysetName);
        if (before.State != PlaysetState.Private)
            throw new SdkRpc.RpcFailure("playset_not_private");

        IPlaysetPublishingResult? published = null;
        string? issue = null;
        try
        {
            await context.Mods.PauseDownloads();
            var staging = await context.Mods.Publishing.GetPlaysetStagingData(
                id.ToString(CultureInfo.InvariantCulture));
            if (staging is null)
                throw new SdkRpc.RpcFailure("playset_not_found");
            var builder = staging.WithDisplayName(request.PlaysetName);
            builder = builder.WithDescription(request.Description!);
            published = await context.Mods.Publishing.PublishPlayset(builder);
            if (published?.Success != true)
                issue = "sdk_rejected";
        }
        catch (SdkRpc.RpcFailure failure) { issue = failure.Code; }
        catch (Exception) { issue = "sdk_failure"; }

        for (var attempt = 0; attempt < 2; attempt++)
        {
            var listed = await FindExactOwned(context, id, request.PlaysetName);
            if (listed is not null && listed.State == PlaysetState.Public
                && !string.IsNullOrEmpty(listed.LatestPublicVersion))
                return new Receipt(id, listed.Name ?? request.PlaysetName, true,
                    published?.Success == true ? null : issue);
            if (attempt == 0)
                await Task.Delay(300);
        }
        throw new SdkRpc.RpcFailure(issue is null or "sdk_failure" ? "playset_share_unconfirmed" : issue);
    }

    public static async Task<object> Import(IContext context, SdkRpc.Request request)
    {
        var source = request.PlaysetId;
        var expectedName = request.SourceName;
        var finalName = request.PlaysetName;
        if (source <= 0 || !ValidName(expectedName) || !ValidName(finalName))
            throw new SdkRpc.RpcFailure("invalid_request");
        var shared = await SharedById(context, source, expectedName, request.Creator);
        if (shared.State != PlaysetState.Public
            || string.IsNullOrEmpty(shared.LatestPublicVersion)
            || shared.LatestPublicVersion != request.SourceVersion)
            throw new SdkRpc.RpcFailure("shared_playset_unavailable");

        string? issue = null;
        try
        {
            await context.Mods.PauseDownloads();
            var cloned = await context.Mods.Playsets.ClonePlayset(
                source.ToString(CultureInfo.InvariantCulture),
                shared.LatestPublicVersion, new PlaysetPresentation { Name = finalName });
            if (cloned is null || cloned.Success != ResultStatus.Success
                || !int.TryParse(cloned.Id, NumberStyles.None, CultureInfo.InvariantCulture,
                    out var newId) || newId <= 0 || newId == source)
                throw new SdkRpc.RpcFailure("playset_import_unconfirmed");
            var after = await OwnedById(context, newId, finalName);
            if (after.State != PlaysetState.Private)
                throw new SdkRpc.RpcFailure("playset_import_unconfirmed");
            return new Receipt(newId, finalName, true, null);
        }
        catch (SdkRpc.RpcFailure failure) { issue = failure.Code; }
        catch (Exception) { issue = "sdk_failure"; }
        throw new SdkRpc.RpcFailure(issue ?? "playset_import_unconfirmed");
    }

    public static async Task<object> SharedByCreator(IContext context, SdkRpc.Request request)
    {
        if (ValidCreator(request.Creator))
        {
            var shared = await context.Mods.Playsets.ListSharedPlaysetsByCreator(request.Creator);
            SdkRpc.Require(shared);
            return shared.AllPlaysets.Where(set => set.State == PlaysetState.Public)
                .Select(set => new {
                    id = ParseId(set.Id), name = set.Name ?? "", count = set.ModsCount,
                    latestPublicVersion = set.LatestPublicVersion ?? "", author = set.Author ?? "",
                    state = set.State.ToString(), ownership = set.Ownership.ToString(), creator = request.Creator
                }).ToArray();
        }
        throw new SdkRpc.RpcFailure("invalid_request");
    }

    private static bool ValidName([NotNullWhen(true)] string? value) =>
        !string.IsNullOrWhiteSpace(value) && value.Length <= 100
        && !value.Any(char.IsControl);

    private static bool ValidDescription([NotNullWhen(true)] string? value) =>
        value is not null && value.Length <= 4000 && !value.Any(char.IsControl);

    private static bool ValidCreator([NotNullWhen(true)] string? value) =>
        !string.IsNullOrWhiteSpace(value) && value.Length <= 128 && !value.Any(char.IsControl);

    private static async Task<Playset> OwnedById(IContext context, int id, string expectedName)
    {
        var sets = await OnlineOwned(context);
        var matching = sets.Where(set =>
            set.Id == id.ToString(CultureInfo.InvariantCulture)
            && set.Ownership == PlaysetOwnership.OwnedByCurrentUser).ToArray();
        if (matching.Length != 1 || matching[0].Name != expectedName)
            throw new SdkRpc.RpcFailure("playset_changed");
        return matching[0];
    }

    private static async Task<Playset?> FindExactOwned(IContext context, int id, string name)
    {
        var sets = await OnlineOwned(context);
        return sets.SingleOrDefault(set =>
            set.Id == id.ToString(CultureInfo.InvariantCulture)
            && set.Ownership == PlaysetOwnership.OwnedByCurrentUser
            && set.Name == name);
    }

    private static async Task<Playset> SharedById(IContext context, int id, string expectedName, string? creator)
    {
        var sets = ValidCreator(creator)
            ? await context.Mods.Playsets.ListSharedPlaysetsByCreator(creator)
            : await context.Mods.Playsets.ListAllPlaysets(includeOnline: true, includeShared: true);
        SdkRpc.Require(sets);
        var matching = sets.AllPlaysets.Where(set =>
            ParseId(set.Id) == id).ToArray();
        if (matching.Length != 1 || matching[0].Name != expectedName
            || matching[0].Ownership == PlaysetOwnership.OwnedByCurrentUser)
            throw new SdkRpc.RpcFailure("shared_playset_changed");
        return matching[0];
    }

    private static async Task<Playset[]> OnlineOwned(IContext context)
    {
        var listed = await context.Mods.Playsets.ListAllPlaysets(includeOnline: true, includeShared: false);
        SdkRpc.Require(listed);
        return listed.AllPlaysets.Where(set =>
            set.Ownership == PlaysetOwnership.OwnedByCurrentUser).ToArray();
    }

    private static int ParseId(string value) =>
        int.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var parsed)
        && parsed > 0 ? parsed : throw new SdkRpc.RpcFailure("incomplete_readback");
}
