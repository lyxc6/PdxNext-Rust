use std::path::Path;
use std::process::Command;

use pdxnext_rust::steam::host::{HostProcessOutput, EXIT_FAILURE};
use pdxnext_rust::workshop::subscription::STATUS_VERB;

#[test]
fn read_only_status_routes_through_the_launcher_host() {
    let invalid_library = Path::new(env!("CARGO_MANIFEST_DIR")).join(file!());
    let item_id = u64::from(u32::MAX) + 123;
    let output = Command::new(env!("CARGO_BIN_EXE_pdxnext-rust"))
        .args(["--steam-host", STATUS_VERB, "255710"])
        .arg(invalid_library)
        .arg(item_id.to_string())
        .output()
        .expect("launch the one-shot Workshop status host");
    let output = HostProcessOutput {
        exit_code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    };
    assert_eq!(output.exit_code, Some(EXIT_FAILURE));
    let result = output
        .result_json()
        .expect("Workshop host emitted its structured result");
    assert_eq!(result["ok"], false);
    assert_eq!(result["appId"], 255710);
    assert_eq!(result["itemId"], item_id);
    assert_eq!(result["code"], "missingLibrary");
}
