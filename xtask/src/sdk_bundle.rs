use crate::{package::sha256_hex, paths::Context};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

const STEAM_DLL: &str = "steam_api64.dll";
const PARADOX_HOST: &str = "ParadoxModsHost.exe";
const PARADOX_DLLS: [&str; 4] = [
    "PDX.SDK.dll",
    "PDX.SDK.Contracts.dll",
    "PDX.SDK.Network.dll",
    "External.dll",
];

#[derive(Deserialize, Serialize)]
struct Source {
    version: String,
    source: String,
    archive_sha256: Option<String>,
    files: BTreeMap<String, String>,
}

#[derive(Deserialize, Serialize)]
struct Lock {
    platform: String,
    dotnet_runtime: String,
    steam: Source,
    paradox: Source,
}

pub struct Inputs {
    root: PathBuf,
    lock: Lock,
    pub development: bool,
}

impl Inputs {
    pub fn load() -> Result<Self, String> {
        let root = std::env::var_os("PDXNEXT_SDK_INPUT_DIR")
            .map(PathBuf::from)
            .ok_or("Set PDXNEXT_SDK_INPUT_DIR to the pinned SDK input directory")?;
        let root = root.canonicalize().map_err(|error| format!("SDK inputs: {error}"))?;
        let development = std::env::var("PDXNEXT_SDK_DEV").as_deref() == Ok("1");
        let lock: Lock = serde_json::from_slice(&read(&root.join("sdk-lock.json"))?)
            .map_err(|error| format!("sdk-lock.json: {error}"))?;
        if lock.platform != "win-x64"
            || !lock.dotnet_runtime.starts_with("10.0.")
            || lock.dotnet_runtime[5..].is_empty()
            || !lock.dotnet_runtime[5..].bytes().all(|c| c.is_ascii_digit())
        {
            return Err("SDK lock must select win-x64 and an exact .NET 10 runtime version".into());
        }
        for source in [&lock.steam, &lock.paradox] {
            if source.version.trim().is_empty() || source.source.trim().is_empty()
                || (source.archive_sha256.is_none() && !development)
                || source.archive_sha256.as_deref().is_some_and(|hash| !valid_hash(hash))
            {
                return Err("SDK lock must record version, source and a valid archive SHA-256 (optional for development)".into());
            }
        }
        Ok(Self { root, lock, development })
    }

    pub fn stage(&self, context: &Context) -> Result<PathBuf, String> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)
            .map_err(|error| error.to_string())?.as_nanos();
        let bundle = context.artifacts_dir().join("sdk-packages")
            .join(format!("{}-{stamp}", std::process::id()));
        let runtime = bundle.join("runtime");
        let steam = runtime.join("steam");
        let paradox = runtime.join("paradox");
        let paradox_input = bundle.join("paradox-input");
        for directory in [&steam, &paradox, &paradox_input] {
            fs::create_dir_all(directory)
                .map_err(|error| format!("create {}: {error}", directory.display()))?;
        }

        let steam_bytes = self.read_pinned("steam", STEAM_DLL, &self.lock.steam)?;
        require_pe_x64(&steam_bytes, STEAM_DLL)?;
        write(&steam.join(STEAM_DLL), &steam_bytes)?;
        for name in PARADOX_DLLS {
            let bytes = self.read_pinned("paradox", name, &self.lock.paradox)?;
            write(&paradox_input.join(name), &bytes)?;
        }
        let project = context.root.join("tools/paradox-mods-host/ParadoxModsHost.csproj");
        let nuget_config = bundle.join("NuGet.Config");
        write(&nuget_config, br#"<configuration>
  <packageSources><clear/><add key="nuget.org" value="https://api.nuget.org/v3/index.json"/></packageSources>
  <fallbackPackageFolders><clear/></fallbackPackageFolders>
</configuration>"#)?;
        let status = Command::new("dotnet")
            .args(["publish", "-c", "Release", "-r", "win-x64", "--self-contained", "true", "-o"])
            .arg(&paradox)
            .arg(format!("-p:PdxSdkDir={}", paradox_input.display()))
            .arg(format!("-p:RuntimeFrameworkVersion={}", self.lock.dotnet_runtime))
            .arg(format!("-p:RestoreConfigFile={}", nuget_config.display()))
            .arg("-p:DebugType=None")
            .arg("-p:DebugSymbols=false")
            .arg("--artifacts-path")
            .arg(bundle.join("dotnet-build"))
            .arg(project)
            .status().map_err(|error| format!("publish Paradox SDK host: {error}"))?;
        if !status.success() {
            return Err(format!("Paradox SDK host publish failed: {status}"));
        }
        let host = paradox.join(PARADOX_HOST);
        require_pe_x64(&read(&host)?, PARADOX_HOST)?;
        for name in PARADOX_DLLS {
            let expected = read(&paradox_input.join(name))?;
            if read(&paradox.join(name))? != expected {
                return Err(format!("published Paradox SDK file differs from locked input: {name}"));
            }
        }
        require_pe_x64(&read(&paradox.join("coreclr.dll"))?, "coreclr.dll")?;
        let output = Command::new(&host).arg("--sdk-version").output()
            .map_err(|error| format!("start published Paradox host: {error}"))?;
        let actual = String::from_utf8_lossy(&output.stdout);
        if !output.status.success() || actual.trim() != self.lock.paradox.version {
            return Err(format!("published Paradox SDK did not report locked version {} (reported {})",
                self.lock.paradox.version, actual.trim()));
        }

        let metadata = json!({"development": self.development, "sdk": self.lock});
        write(&runtime.join("sdk-versions.json"), &json_bytes(&metadata)?)?;
        Ok(bundle)
    }

    fn read_pinned(&self, platform: &str, name: &str, source: &Source) -> Result<Vec<u8>, String> {
        let expected = source.files.get(name).filter(|hash| valid_hash(hash))
            .ok_or_else(|| format!("SDK lock is missing a valid SHA-256 for {platform}/{name}"))?;
        let bytes = read(&self.root.join(platform).join(name))?;
        if !sha256_hex(&bytes).eq_ignore_ascii_case(expected) {
            return Err(format!("SDK input checksum mismatch: {platform}/{name}"));
        }
        Ok(bytes)
    }
}

pub fn release_files(
    bundle: &Path,
    app: &[u8],
    mcp: &[u8],
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut entries = Vec::new();
    collect(bundle, &bundle.join("runtime"), &mut entries)?;
    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let files: Vec<_> = [("pdxnext-rust.exe", app), ("pdxnext-mcp.exe", mcp)].into_iter()
        .chain(entries.iter().map(|(name, bytes)| (name.as_str(), bytes.as_slice())))
        .map(|(path, bytes)| json!({"path": path, "sha256": sha256_hex(bytes)}))
        .collect();
    let manifest = json_bytes(&json!({"schemaVersion": 1, "files": files}))?;
    write(&bundle.join("release-files.json"), &manifest)?;
    entries.push(("release-files.json".into(), manifest));
    Ok(entries)
}

fn collect(bundle: &Path, dir: &Path, entries: &mut Vec<(String, Vec<u8>)>) -> Result<(), String> {
    for entry in fs::read_dir(dir).map_err(|error| format!("read {}: {error}", dir.display()))? {
        let entry = entry.map_err(|error| error.to_string())?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        if kind.is_dir() {
            collect(bundle, &path, entries)?;
        } else if kind.is_file() {
            let relative = path.strip_prefix(bundle).map_err(|error| error.to_string())?;
            let name = relative.to_str().ok_or("SDK publish output has a non-UTF-8 path")?;
            entries.push((name.replace('\\', "/"), read(&path)?));
        } else {
            return Err(format!("unexpected SDK publish output: {}", path.display()));
        }
    }
    Ok(())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn require_pe_x64(bytes: &[u8], name: &str) -> Result<(), String> {
    let offset = bytes.get(60..64).map(|offset| u32::from_le_bytes(offset.try_into().unwrap()) as usize);
    if bytes.starts_with(b"MZ") && offset.and_then(|offset| bytes.get(offset..offset.saturating_add(6)))
        == Some(b"PE\0\0\x64\x86")
    {
        Ok(())
    } else {
        Err(format!("{name} is not a Windows x64 PE image"))
    }
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))
}

fn write(path: &Path, bytes: &[u8]) -> Result<(), String> {
    fs::write(path, bytes).map_err(|error| format!("write {}: {error}", path.display()))
}

fn json_bytes(value: &serde_json::Value) -> Result<Vec<u8>, String> {
    serde_json::to_vec_pretty(value).map_err(|error| error.to_string())
}
