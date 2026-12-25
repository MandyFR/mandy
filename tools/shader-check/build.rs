//! Compiles the vertex shaders the pixel replacements are linked with. The compiler is dxc: the one `DXC` names, else
//! `dxc` on the path.
use std::{env, path::Path, process::Command};

fn main() {
    println!("cargo:rerun-if-env-changed=DXC");
    println!("cargo:rerun-if-changed=src/vertex");
    let out = env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let dxc = env::var("DXC").unwrap_or_else(|_| "dxc".into());
    for name in ["plain", "instance", "surface"] {
        let to = Path::new(&out).join(format!("{name}.dxil"));
        let status = Command::new(&dxc)
            .args(["-nologo", "-T", "vs_6_0", "-E", "main", "-HV", "2021", "-Qstrip_reflect", "-Fo"])
            .arg(&to)
            .arg(format!("src/vertex/{name}.hlsl"))
            .status()
            .unwrap_or_else(|e| panic!("dxc did not start: {e}; name the compiler in DXC"));
        assert!(status.success(), "{name}.hlsl does not compile");
    }
}
