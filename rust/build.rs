use std::path::Path;

fn main() -> std::io::Result<()> {
    const SOUNDS: &str = "../assets";
    println!("cargo:rerun-if-changed={SOUNDS}");
    println!("cargo:rerun-if-changed=assets/hunt_stats.ico");
    let mut resources = winresource::WindowsResource::new();
    resources
        .set_icon("assets/hunt_stats.ico")
        .set("FileDescription", "Hunt: Stats")
        .set("ProductName", "Hunt: Stats")
        .set("OriginalFilename", "hunt_stats.exe");

    // Only the two optional, user-supplied sounds can be absent in a fresh checkout.
    for name in ["cemetery", "civilwar", "colorado", "creek", "kill", "death"] {
        let path = format!("{SOUNDS}/{name}.wav");
        if matches!(name, "kill" | "death") && !Path::new(&path).is_file() {
            continue;
        }
        resources.append_rc_content(&format!(r#"{name} WAVE "{path}""#));
    }
    for i in 1..=13 {
        resources.append_rc_content(&format!(r#"sx_kill_{i} WAVE "{SOUNDS}/sx_kill_{i}.wav""#));
    }
    resources.compile()
}
