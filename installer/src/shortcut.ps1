$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$mode = [string]$env:PDXNEXT_SHORTCUT_MODE
$exe = [string]$env:PDXNEXT_SHORTCUT_EXE
$installDir = [string]$env:PDXNEXT_SHORTCUT_DIR
$machine = ([string]$env:PDXNEXT_SHORTCUT_MACHINE) -eq '1'
$appId = [string]$env:PDXNEXT_SHORTCUT_AUMID
$shortcutName = [string]$env:PDXNEXT_SHORTCUT_NAME

if ([string]::IsNullOrWhiteSpace($shortcutName)) {
    $shortcutName = 'PdxNext-Rust.lnk'
}
if ([string]::IsNullOrWhiteSpace($exe) -or [string]::IsNullOrWhiteSpace($installDir)) {
    throw 'PDXNEXT_SHORTCUT_EXE and PDXNEXT_SHORTCUT_DIR are required.'
}

$exe = [IO.Path]::GetFullPath($exe)
$installDir = [IO.Path]::GetFullPath($installDir).TrimEnd([char[]]@('\', '/'))
$separator = [IO.Path]::DirectorySeparatorChar
$shell = New-Object -ComObject WScript.Shell

function Get-ShortcutTarget {
    param([string]$Path)
    try {
        return [string]($shell.CreateShortcut($Path).TargetPath)
    } catch {
        return ''
    }
}

function Test-OurShortcut {
    param([string]$Target)
    if ([string]::IsNullOrWhiteSpace($Target)) {
        return $false
    }
    try {
        $full = [IO.Path]::GetFullPath($Target)
    } catch {
        return $false
    }
    if ($full.Equals($exe, [StringComparison]::OrdinalIgnoreCase)) {
        return $true
    }
    $prefix = $installDir + $separator
    return $full.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase) -and
        ([IO.Path]::GetFileName($full) -ieq 'pdxnext-rust.exe')
}

function Get-StartMenuRoot {
    $base = if ($machine) { $env:ALLUSERSPROFILE } else { $env:APPDATA }
    if ([string]::IsNullOrWhiteSpace($base)) {
        return ''
    }
    return Join-Path $base 'Microsoft\Windows\Start Menu\Programs'
}

function Get-DesktopRoots {
    $roots = New-Object System.Collections.Generic.List[string]
    if ($machine) {
        if (-not [string]::IsNullOrWhiteSpace($env:PUBLIC)) {
            [void]$roots.Add((Join-Path $env:PUBLIC 'Desktop'))
        }
    } elseif (-not [string]::IsNullOrWhiteSpace($env:USERPROFILE)) {
        [void]$roots.Add((Join-Path $env:USERPROFILE 'Desktop'))
    }
    if ($env:PDXNEXT_SHORTCUT_ISOLATED -ne '1') {
        $known = if ($machine) {
            [Environment]::GetFolderPath('CommonDesktopDirectory')
        } else {
            [Environment]::GetFolderPath('Desktop')
        }
        if (-not [string]::IsNullOrWhiteSpace($known)) {
            [void]$roots.Add($known)
        }
    }
    return $roots | Select-Object -Unique
}

function Get-ShortcutRoots {
    $roots = New-Object System.Collections.Generic.List[string]
    $candidates = @((Get-StartMenuRoot)) + @(Get-DesktopRoots)
    foreach ($root in $candidates) {
        if (-not [string]::IsNullOrWhiteSpace($root) -and (Test-Path -LiteralPath $root)) {
            [void]$roots.Add($root)
        }
    }
    return $roots
}

function Set-AppUserModelId {
    param([string]$Path)
    if ([string]::IsNullOrWhiteSpace($appId)) {
        return
    }
    try {
        if (-not ('PdxNext.ShortcutProperties' -as [type])) {
            Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace PdxNext {
    [ComImport, Guid("00021401-0000-0000-C000-000000000046")]
    internal class ShellLink {
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("000214F9-0000-0000-C000-000000000046")]
    internal interface IShellLinkW {
        void GetPath([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszFile, int cch, IntPtr pfd, uint fFlags);
        void GetIDList(out IntPtr ppidl);
        void SetIDList(IntPtr pidl);
        void GetDescription([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszName, int cch);
        void SetDescription([MarshalAs(UnmanagedType.LPWStr)] string pszName);
        void GetWorkingDirectory([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszDir, int cch);
        void SetWorkingDirectory([MarshalAs(UnmanagedType.LPWStr)] string pszDir);
        void GetArguments([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszArgs, int cch);
        void SetArguments([MarshalAs(UnmanagedType.LPWStr)] string pszArgs);
        void GetHotkey(out short pwHotkey);
        void SetHotkey(short wHotkey);
        void GetShowCmd(out int piShowCmd);
        void SetShowCmd(int iShowCmd);
        void GetIconLocation([Out, MarshalAs(UnmanagedType.LPWStr)] StringBuilder pszIconPath, int cch, out int piIcon);
        void SetIconLocation([MarshalAs(UnmanagedType.LPWStr)] string pszIconPath, int iIcon);
        void SetRelativePath([MarshalAs(UnmanagedType.LPWStr)] string pszPathRel, uint dwReserved);
        void Resolve(IntPtr hwnd, uint fFlags);
        void SetPath([MarshalAs(UnmanagedType.LPWStr)] string pszFile);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("0000010b-0000-0000-C000-000000000046")]
    internal interface IPersistFile {
        void GetClassID(out Guid pClassID);
        void IsDirty();
        void Load([MarshalAs(UnmanagedType.LPWStr)] string pszFileName, uint dwMode);
        void Save([MarshalAs(UnmanagedType.LPWStr)] string pszFileName, [MarshalAs(UnmanagedType.Bool)] bool fRemember);
        void SaveCompleted([MarshalAs(UnmanagedType.LPWStr)] string pszFileName);
        void GetCurFile([MarshalAs(UnmanagedType.LPWStr)] out string ppszFileName);
    }

    [ComImport, InterfaceType(ComInterfaceType.InterfaceIsIUnknown), Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99")]
    internal interface IPropertyStore {
        void GetCount(out uint cProps);
        void GetAt(uint iProp, out PROPERTYKEY pkey);
        void GetValue(ref PROPERTYKEY key, out PROPVARIANT pv);
        void SetValue(ref PROPERTYKEY key, ref PROPVARIANT pv);
        void Commit();
    }

    [StructLayout(LayoutKind.Sequential, Pack = 4)]
    internal struct PROPERTYKEY {
        public Guid fmtid;
        public uint pid;
    }

    [StructLayout(LayoutKind.Explicit)]
    internal struct PROPVARIANT {
        [FieldOffset(0)]
        public ushort vt;
        [FieldOffset(8)]
        public IntPtr pointerValue;
    }

    public static class ShortcutProperties {
        [DllImport("shell32.dll", CharSet = CharSet.Unicode)]
        private static extern void SHChangeNotify(int eventId, uint flags, string item1, IntPtr item2);

        public static void SetAppUserModelId(string path, string id) {
            var link = (IShellLinkW)new ShellLink();
            var file = (IPersistFile)link;
            file.Load(path, 2);

            var key = new PROPERTYKEY();
            key.fmtid = new Guid("9F4C2855-9F79-4B39-A8D0-E1D42DE1D5F3");
            key.pid = 5;

            var value = new PROPVARIANT();
            value.vt = 31;
            value.pointerValue = Marshal.StringToCoTaskMemUni(id);
            try {
                var store = (IPropertyStore)link;
                store.SetValue(ref key, ref value);
                store.Commit();
            } finally {
                Marshal.FreeCoTaskMem(value.pointerValue);
            }
            file.Save(path, true);
        }

        public static void Refresh(string path) {
            SHChangeNotify(0x2000, 0x0005, path, IntPtr.Zero);
        }
    }
}
'@
        }
        [PdxNext.ShortcutProperties]::SetAppUserModelId($Path, $appId)
        [PdxNext.ShortcutProperties]::Refresh($Path)
    } catch {
        Write-Warning ("AppUserModelID was not applied to {0}: {1}" -f $Path, $_.Exception.Message)
    }
}

function Set-ShortcutEntry {
    param([string]$Path, [bool]$Create)
    $shortcut = $shell.CreateShortcut($Path)
    if ($Create) {
        $shortcut.TargetPath = $exe
        $shortcut.WorkingDirectory = $installDir
        $shortcut.Description = 'PdxNext-Rust'
    }
    $shortcut.IconLocation = ($exe + ',0')
    $shortcut.Save()
    Set-AppUserModelId $Path
}

$links = New-Object System.Collections.Generic.List[object]
foreach ($root in Get-ShortcutRoots) {
    foreach ($item in @(Get-ChildItem -LiteralPath $root -Filter *.lnk -File -Recurse -ErrorAction SilentlyContinue)) {
        [void]$links.Add($item)
    }
}
$ourLinks = @($links | Where-Object { Test-OurShortcut (Get-ShortcutTarget $_.FullName) })

if ($mode -eq 'install') {
    foreach ($link in $ourLinks) {
        try {
            Set-ShortcutEntry $link.FullName $false
        } catch {
            Write-Warning ("Could not update shortcut {0}: {1}" -f $link.FullName, $_.Exception.Message)
        }
    }

    $startRoot = Get-StartMenuRoot
    $hasStartMenuLink = $false
    if (-not [string]::IsNullOrWhiteSpace($startRoot)) {
        $hasStartMenuLink = @($ourLinks | Where-Object {
            $_.FullName.StartsWith($startRoot, [StringComparison]::OrdinalIgnoreCase)
        }).Count -gt 0
    }
    if (-not $hasStartMenuLink -and -not [string]::IsNullOrWhiteSpace($startRoot)) {
        $canonical = Join-Path $startRoot $shortcutName
        if (Test-Path -LiteralPath $canonical) {
            if (Test-OurShortcut (Get-ShortcutTarget $canonical)) {
                try {
                    Set-ShortcutEntry $canonical $false
                } catch {
                    Write-Warning ("Could not update shortcut {0}: {1}" -f $canonical, $_.Exception.Message)
                }
            } else {
                Write-Warning ("Leaving unrelated shortcut untouched: {0}" -f $canonical)
            }
        } else {
            New-Item -ItemType Directory -Force -Path $startRoot | Out-Null
            Set-ShortcutEntry $canonical $true
        }
    }
} elseif ($mode -eq 'uninstall') {
    foreach ($link in $ourLinks) {
        try {
            Remove-Item -LiteralPath $link.FullName -Force
        } catch {
            Write-Warning ("Could not remove shortcut {0}: {1}" -f $link.FullName, $_.Exception.Message)
        }
    }
} else {
    throw ("Unknown shortcut mode: {0}" -f $mode)
}
