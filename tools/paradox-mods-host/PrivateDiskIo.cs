using System.Security.Cryptography;
using PDX.SDK.Contracts.Util;

// The SDK's account cache normally uses plain files. Keep those files in
// process memory while ordinary package and playset state lives in the
// dedicated SDK root supplied by the launcher.
internal sealed class PrivateDiskIo(string root) : IDiskIO, IDisposable
{
    private readonly string _root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(root));
    private readonly Dictionary<string, byte[]> _session = new(StringComparer.OrdinalIgnoreCase);
    private readonly object _lock = new();

    private bool IsSession(string path) => !path.StartsWith(
        Path.Combine(_root, "mods") + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase);

    public byte[]? SnapshotSession()
    {
        lock (_lock)
            return _session.TryGetValue(Path.Combine(_root, "database.json"), out var bytes)
                ? bytes.ToArray() : null;
    }

    private string Guard(string path)
    {
        var full = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        if (!full.Equals(_root, StringComparison.OrdinalIgnoreCase) &&
            !full.StartsWith(_root + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase))
            throw new IOException("SDK file escaped its data directory");
        for (string? item = full; item is not null; item = Path.GetDirectoryName(item))
        {
            if ((File.Exists(item) || Directory.Exists(item)) &&
                File.GetAttributes(item).HasFlag(FileAttributes.ReparsePoint))
                throw new IOException("SDK file used a reparse point");
        }
        return full;
    }

    private void SaveSession(string path, byte[] value)
    {
        lock (_lock)
        {
            if (_session.Remove(path, out var prior))
                CryptographicOperations.ZeroMemory(prior);
            _session.Add(path, value);
        }
    }

    public bool PathExists(string path)
    {
        path = Guard(path);
        if (!IsSession(path))
            return File.Exists(path) || Directory.Exists(path);
        lock (_lock)
            return Directory.Exists(path) || _session.ContainsKey(path);
    }

    public string GetDirectoryName(string path) => Path.GetDirectoryName(Guard(path))!;

    public void Delete(string path)
    {
        path = Guard(path);
        if (!IsSession(path))
        {
            File.Delete(path);
            return;
        }
        lock (_lock)
            if (_session.Remove(path, out var value))
                CryptographicOperations.ZeroMemory(value);
    }

    public void DeleteDirectory(string path, bool recursive)
    {
        path = Guard(path);
        if (path.Equals(_root, StringComparison.OrdinalIgnoreCase))
            throw new IOException("SDK root cannot be deleted");
        if (recursive)
            CheckTree(path);
        Directory.Delete(path, recursive);
    }

    public void CreateDirectory(string path) => Directory.CreateDirectory(Guard(path));

    public bool CopyFile(string sourceFile, string targetFile, bool failIfExists = false)
    {
        var source = Guard(sourceFile);
        var target = Guard(targetFile);
        if (IsSession(source) || IsSession(target))
            throw new IOException("SDK account cache cannot be copied");
        if (failIfExists && File.Exists(target))
            return false;
        File.Copy(source, target, overwrite: !failIfExists);
        return true;
    }

    public bool CopyDirectory(string sourceDir, string targetDir, bool recursive = true, bool failIfExists = false)
    {
        var source = Guard(sourceDir);
        var target = Guard(targetDir);
        if (failIfExists && Directory.Exists(target))
            return false;
        Directory.CreateDirectory(target);
        foreach (var file in Directory.EnumerateFiles(source))
            if (!CopyFile(file, Path.Combine(target, Path.GetFileName(file)), failIfExists))
                return false;
        if (recursive)
            foreach (var dir in Directory.EnumerateDirectories(source))
                if (!CopyDirectory(dir, Path.Combine(target, Path.GetFileName(dir)), true, failIfExists))
                    return false;
        return true;
    }

    public List<string> ListDirectories(string path) =>
        Directory.EnumerateDirectories(Guard(path)).Select(Guard).ToList();

    public List<string> FindSubdirectoriesRecursive(string root, string path)
    {
        // The SDK cleans temporary storage before it exists on first startup.
        var directory = Guard(Path.Combine(root, path));
        return Directory.Exists(directory) ? WalkDirectories(directory).ToList() : new();
    }

    public List<string> ListFiles(string path) =>
        Directory.EnumerateFiles(Guard(path)).Select(Guard).Where(file => !IsSession(file)).ToList();

    public List<string> ListFilesRecursive(string path, string searchPattern = "*")
    {
        path = Guard(path);
        return WalkDirectories(path).Prepend(path)
            .SelectMany(dir => Directory.EnumerateFiles(dir, searchPattern))
            .Select(Guard).Where(file => !IsSession(file)).ToList();
    }

    private IEnumerable<string> WalkDirectories(string path)
    {
        foreach (var child in Directory.EnumerateDirectories(Guard(path)))
        {
            yield return Guard(child);
            foreach (var descendant in WalkDirectories(child))
                yield return descendant;
        }
    }

    private void CheckTree(string root)
    {
        foreach (var path in WalkDirectories(root).Prepend(root))
            foreach (var file in Directory.EnumerateFiles(path))
                Guard(file);
    }

    public Stream CreateFileStream(string path, FileMode mode, FileAccess access, FileShare share)
    {
        path = Guard(path);
        if (!IsSession(path))
            return new FileStream(path, mode, access, share);
        lock (_lock)
        {
            _session.TryGetValue(path, out var value);
            if (value is null && mode is FileMode.Open or FileMode.Truncate)
                throw new FileNotFoundException();
            if (value is not null && mode == FileMode.CreateNew)
                throw new IOException("SDK account cache already exists");
            if (access == FileAccess.Read)
                return new SessionStream(value, null, false);
            var initial = mode is FileMode.Create or FileMode.CreateNew or FileMode.Truncate ? null : value;
            return new SessionStream(initial, bytes => SaveSession(path, bytes), mode == FileMode.Append);
        }
    }

    public int GetFileAttributes(string path) =>
        IsSession(Guard(path)) && !Directory.Exists(path) && PathExists(path)
            ? (int)FileAttributes.Normal : (int)File.GetAttributes(Guard(path));

    void IDiskIO.CopyFile(string sourceFile, string targetFile, bool failIfExists)
    {
        if (!CopyFile(sourceFile, targetFile, failIfExists))
            throw new IOException("SDK copy destination already exists");
    }

    public void DeleteFile(string path) => Delete(path);

    public void MoveDirectory(string sourcePath, string targetPath)
    {
        var source = Guard(sourcePath);
        var target = Guard(targetPath);
        CheckTree(source);
        Directory.Move(source, target);
    }

    public DateTime GetCreationTime(string path) => File.GetCreationTime(Guard(path));
    public DateTime GetLastWriteTime(string path) => File.GetLastWriteTime(Guard(path));
    public void Commit(string path) => _ = Guard(path);
    public void CommitAll() { }
    public void RegisterMountForCommit(string mountName) { }

    public void Dispose()
    {
        lock (_lock)
        {
            foreach (var value in _session.Values)
                CryptographicOperations.ZeroMemory(value);
            _session.Clear();
        }
    }

    private sealed class SessionStream : MemoryStream
    {
        private Action<byte[]>? _save;

        public SessionStream(byte[]? bytes, Action<byte[]>? save, bool append)
        {
            if (bytes is not null)
                Write(bytes);
            if (!append)
                Position = 0;
            _save = save;
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing && TryGetBuffer(out var buffer))
            {
                var save = Interlocked.Exchange(ref _save, null);
                if (save is not null)
                    save(ToArray());
                CryptographicOperations.ZeroMemory(buffer.AsSpan());
            }
            base.Dispose(disposing);
        }
    }
}
