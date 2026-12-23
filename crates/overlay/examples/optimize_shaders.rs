//! Check the two bundled Vulkan modules against the pinned Rune archive.
//! Pass --write to regenerate them with the development shell's SPIR-V Tools.
use rune::gpu::builtin_spv::{lookup_builtin_spv_key, register_uber_spv_library};
use std::{
    fs,
    io::{self, Write},
    path::Path,
    process::{Command, Stdio},
};

fn run(tool: &str, args: &[&str], input: &[u8]) -> io::Result<Vec<u8>> {
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(input)?;
    let output = child.wait_with_output()?;
    if !output.status.success() {
        return Err(io::Error::other(format!("{tool} failed")));
    }
    Ok(output.stdout)
}

fn main() -> io::Result<()> {
    let write = match std::env::args().skip(1).collect::<Vec<_>>().as_slice() {
        [] => false,
        [arg] if arg == "--write" => true,
        _ => return Err(io::Error::other("usage: optimize_shaders [--write]")),
    };
    register_uber_spv_library();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/rune");
    for (name, key) in [
        ("windfoil.spv", "d55d28a918db7a1555c89e6b671c5284"),
        ("glyph.spv", "3a93940b6f5f2dc889caf3fc4935f3b5"),
    ] {
        let words = lookup_builtin_spv_key(key)
            .ok_or_else(|| io::Error::other(format!("missing Rune shader {key}")))?;
        let source: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
        let optimized = run("spirv-opt", &["-O", "-", "-o", "-"], &source)?;
        run("spirv-val", &["--target-env", "vulkan1.1", "-"], &optimized)?;
        let path = root.join(name);
        if write {
            fs::write(path, optimized)?;
        } else if fs::read(path)? != optimized {
            return Err(io::Error::other(format!("stale shader: {name}")));
        }
    }
    Ok(())
}
