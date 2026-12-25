using System.Globalization;
using PDX.SDK;
using PDX.SDK.Contracts;
using PDX.SDK.Contracts.Enums;
using PDX.SDK.Contracts.Service.Mods.Enums;
using PDX.SDK.Contracts.Service.Mods.Interfaces;
using PDX.SDK.Contracts.Service.Mods.Models;

internal static class SdkPlaysetUpload
{
    internal sealed record UploadItem(int Id, bool Enabled, int Order);

    internal sealed record Receipt(int Id, bool Complete, object[] Members, string? Issue);

    public static async Task<object> Apply(IContext context, SdkRpc.Request request)
    {
        if (request.PlaysetName is not { Length: 48 } name
            || !name.StartsWith("PdxNext staging ", StringComparison.Ordinal)
            || !name[16..].All(char.IsAsciiHexDigit)
            || name.Any(char.IsControl)
            || request.UploadItems is not { Length: >= 0 and <= 1000 } desired
            || desired.Any(item => item.Id <= 0 || item.Order < 0)
            || desired.Select(item => item.Id).Distinct().Count() != desired.Length
            || request.FinalName is not { Length: > 0 and <= 100 } finalName
            || finalName.Any(char.IsControl)
            || finalName == name
            || request.AllowCreate is null)
            throw new SdkRpc.RpcFailure("invalid_request");

        var targetId = request.PlaysetId;
        if (targetId <= 0)
        {
            var matches = await FindStaging(context, name);
            if (matches.Length > 1)
                throw new SdkRpc.RpcFailure("upload_target_ambiguous");
            if (matches.Length == 1)
            {
                if (!int.TryParse(matches[0].Id, NumberStyles.None, CultureInfo.InvariantCulture,
                        out targetId) || targetId <= 0)
                    throw new SdkRpc.RpcFailure("upload_target_missing");
            }
            else
            {
                if (!request.AllowCreate.Value)
                    throw new SdkRpc.RpcFailure("upload_creation_unconfirmed");
                var created = await context.Mods.CreatePlayset(name);
                if (created.Success != ResultStatus.Success || created.Error is not null
                    || created.Id == "" || created.Id == "0" || created.Name != name
                    || !int.TryParse(created.Id, NumberStyles.None, CultureInfo.InvariantCulture,
                        out targetId) || targetId <= 0)
                    throw new SdkRpc.RpcFailure("playset_creation_unconfirmed");
            }

            // The first phase never renames. A response can be lost after the
            // unique staging target is created or written, and a retry can
            // always find that same target before its id is persisted.
            try
            {
                await context.Mods.Downloads.PauseDownloads();
                await context.Mods.Management.SetModsInPlayset(
                    targetId.ToString(CultureInfo.InvariantCulture),
                    desired.OrderBy(item => item.Order).Select(item => new UploadPlaysetMod(
                        item.Id.ToString(CultureInfo.InvariantCulture), item.Enabled,
                        item.Order + 1) as IPlaysetMod));
                await context.Mods.Downloads.PauseDownloads();
            }
            catch (Exception)
            {
                // The id is deliberately returned even when the write is
                // unconfirmed. Rust persists it before the rename phase.
            }
            object[] stagedMembers;
            try
            {
                stagedMembers = (await ReadOnline(context, targetId)).Cast<object>().ToArray();
            }
            catch
            {
                stagedMembers = [];
            }
            return new Receipt(
                targetId,
                false,
                stagedMembers,
                "目标编号已保存；请再次确认完成最终命名与在线读回。");
        }

        var currentSet = await context.Mods.ListAllPlaysets(includeOnline: true, includeShared: false);
        SdkRpc.Require(currentSet);
        var owned = currentSet.AllPlaysets.Where(playset =>
            playset.Id == targetId.ToString(CultureInfo.InvariantCulture)
            && playset.Ownership == PlaysetOwnership.OwnedByCurrentUser).ToArray();
        if (owned.Length != 1
            || (owned[0].Name != name && owned[0].Name != finalName))
            throw new SdkRpc.RpcFailure("upload_target_missing");

        string issue;
        try
        {
            await context.Mods.Downloads.PauseDownloads();
            await context.Mods.Management.SetModsInPlayset(
                targetId.ToString(CultureInfo.InvariantCulture),
                desired.OrderBy(item => item.Order).Select(item => new UploadPlaysetMod(
                    item.Id.ToString(CultureInfo.InvariantCulture), item.Enabled,
                    item.Order + 1) as IPlaysetMod));
            await context.Mods.Downloads.PauseDownloads();
            var updatedSet = await context.Mods.ListAllPlaysets(
                includeOnline: true, includeShared: false);
            SdkRpc.Require(updatedSet);
            var current = updatedSet.AllPlaysets.SingleOrDefault(playset =>
                playset.Id == targetId.ToString(CultureInfo.InvariantCulture)
                && playset.Ownership == PlaysetOwnership.OwnedByCurrentUser);
            if (current is null)
                throw new SdkRpc.RpcFailure("upload_target_missing");
            if (current.Name == name)
            {
                var renamed = await context.Mods.RenamePlayset(
                    targetId.ToString(CultureInfo.InvariantCulture), finalName);
                SdkRpc.Require(renamed);
            }
            else if (current.Name != finalName)
                throw new SdkRpc.RpcFailure("upload_target_missing");
            var members = await ReadOnline(context, targetId);
            var listedFinal = await context.Mods.ListAllPlaysets(includeOnline: true, includeShared: false);
            SdkRpc.Require(listedFinal);
            if (!listedFinal.AllPlaysets.Any(playset =>
                    playset.Id == targetId.ToString(CultureInfo.InvariantCulture)
                    && playset.Ownership == PlaysetOwnership.OwnedByCurrentUser
                    && playset.Name == finalName))
                throw new SdkRpc.RpcFailure("upload_readback_incomplete");
            var desiredMap = desired.ToDictionary(item => item.Id);
            if (members.Length == desired.Length
                && members.All(member => desiredMap.TryGetValue(member.Id, out var expected)
                    && expected.Enabled == member.Enabled && expected.Order + 1 == member.Order))
            {
                await context.Mods.Downloads.PauseDownloads();
                return new Receipt(targetId, true, members, null);
            }
            issue = "云端成员、启停或顺序与预览不一致，重试会复用此云端集。";
        }
        catch (SdkRpc.RpcFailure failure) when (failure.Code is "network_interrupted" or "timeout")
        {
            issue = "写入未确认，重试前会先读取并核对此云端集。";
        }
        catch (Exception)
        {
            issue = "写入未确认，重试前会先读取并核对此云端集。";
        }

        object[] observed;
        try
        {
            var members = await ReadOnline(context, targetId);
            observed = members.Cast<object>().ToArray();
        }
        catch
        {
            observed = [];
        }
        return new Receipt(targetId, false, observed, issue);
    }

    private static async Task<ReadMember[]> ReadOnline(IContext context, int id)
    {
        var rows = new List<ReadMember>();
        const int size = 100;
        for (var page = 1; page <= 10; page++)
        {
            var result = await context.Mods.ListModsInPlayset(
                id.ToString(CultureInfo.InvariantCulture), size, page, includeOnline: true);
            try { SdkRpc.Require(result); }
            catch (SdkRpc.RpcFailure)
            {
                throw new SdkRpc.RpcFailure("upload_readback_incomplete");
            }
            if (result.Mods is null || result.TotalCount > size * 10)
                throw new SdkRpc.RpcFailure("upload_readback_incomplete");
            foreach (var mod in result.Mods)
                rows.Add(new ReadMember(ParseId(mod.Id), mod.IsEnabled, mod.LoadOrder));
            if (result.TotalCount <= page * size)
                return rows.OrderBy(row => row.Order).ToArray();
            if (result.Mods.Count != size)
                throw new SdkRpc.RpcFailure("upload_readback_incomplete");
        }
        throw new SdkRpc.RpcFailure("upload_readback_incomplete");
    }

    private static async Task<Playset[]> FindStaging(IContext context, string name)
    {
        var listed = await context.Mods.ListAllPlaysets(includeOnline: true, includeShared: false);
        try { SdkRpc.Require(listed); }
        catch (SdkRpc.RpcFailure)
        {
            throw new SdkRpc.RpcFailure("upload_readback_incomplete");
        }
        return listed.AllPlaysets.Where(playset =>
            playset.Ownership == PlaysetOwnership.OwnedByCurrentUser
            && playset.Name == name).ToArray();
    }

    private static int ParseId(string value) =>
        int.TryParse(value, NumberStyles.None, CultureInfo.InvariantCulture, out var parsed)
        && parsed > 0 ? parsed : throw new SdkRpc.RpcFailure("incomplete_readback");
}

internal sealed record ReadMember(int Id, bool Enabled, int Order);

internal sealed class UploadPlaysetMod(string id, bool enabled, int loadOrder) : IPlaysetMod
{
    public SourceType Source => SourceType.PdxMods;
    public string Id { get; set; } = id;
    public string Version { get; set; } = "";
    public int LoadOrder { get; set; } = loadOrder;
    public bool IsEnabled { get; set; } = enabled;
    public string PreferredVersion { get; set; } = "";
}
