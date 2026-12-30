// The shaders as the engine embeds them (`shader!`): no comments, no indentation, every line kept, so a compile error
// still names the line of the file in shaders/.
use std::path::Path;

fn main() {
    // the checkout the script runs for, and paths cargo watches relative to it: `env!` and absolute paths would keep
    // the checkout the script was first built in, whose shaders a target folder carried to another one would embed
    let rel = Path::new("../../shaders");
    let dir = Path::new(&std::env::var_os("CARGO_MANIFEST_DIR").unwrap()).join(rel);
    let out = Path::new(&std::env::var_os("OUT_DIR").unwrap()).join("shaders");
    std::fs::create_dir_all(&out).unwrap();
    println!("cargo:rerun-if-changed={}", rel.display());
    for e in std::fs::read_dir(&dir).unwrap() {
        let path = e.unwrap().path();
        println!("cargo:rerun-if-changed={}", rel.join(path.file_name().unwrap()).display());
        let text = std::fs::read_to_string(&path).unwrap();
        // WGSL has no strings: `//` starts a comment anywhere but inside a block comment
        assert!(!text.contains("/*"), "{}: block comments are not stripped", path.display());
        let lines: Vec<&str> = text.split('\n').map(|l| l.find("//").map_or(l, |i| &l[..i]).trim()).collect();
        std::fs::write(out.join(path.file_name().unwrap()), lines.join("\n")).unwrap();
    }
}
