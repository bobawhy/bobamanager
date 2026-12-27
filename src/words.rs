//! What a process is for, going by how it was started.

/// Browsers, and the many apps that are one inside, split up their work and say
/// so in their command line. Anything else is shown as it was started. `None`
/// when that says nothing.
pub fn purpose(line: &str) -> Option<String> {
    // First comes the program itself, in quotes if there's a space in its path.
    let line = line.trim_start();
    let args = match line.strip_prefix('"') {
        Some(rest) => rest.split_once('"').map_or("", |r| r.1),
        None => line.split_once(char::is_whitespace).map_or("", |r| r.1),
    };
    let mut words = args.split_whitespace();
    let option = |name: &str| args.split_whitespace().find_map(|w| w.strip_prefix(name));
    let says = match option("--type=") {
        Some("renderer") => "Page",
        Some("gpu-process") => "Graphics",
        Some("crashpad-handler" | "crash-handler") => "Crash reports",
        Some("utility") => match option("--utility-sub-type=").unwrap_or("") {
            s if s.contains("NetworkService") => "Network",
            s if s.contains("AudioService") => "Audio",
            s if s.contains("StorageService") => "Storage",
            s if s.contains("VideoCapture") => "Camera",
            _ => "Helper",
        },
        Some(_) => "Helper",
        // Firefox puts the kind last.
        None if words.next() == Some("-contentproc") => match words.last() {
            Some("tab") => "Page",
            Some("gpu") => "Graphics",
            Some("socket") => "Network",
            Some("rdd") => "Video",
            _ => "Helper",
        },
        None => return Some(args.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|s| !s.is_empty()),
    };
    Some(says.into())
}

#[cfg(test)]
mod tests {
    use super::purpose;

    #[test]
    fn command_lines_say_what_a_process_is_for() {
        let says = |s: &str| purpose(s).unwrap_or_default();
        assert_eq!(says(r#""C:\Program Files\Chrome\chrome.exe""#), "");
        assert_eq!(says(r#""C:\Program Files\Chrome\chrome.exe" --type=renderer --lang=en"#), "Page");
        assert_eq!(says(r"Discord.exe --type=gpu-process --user-data-dir=x"), "Graphics");
        assert_eq!(says(r"Discord.exe --type=utility --utility-sub-type=network.mojom.NetworkService --lang=en"), "Network");
        assert_eq!(says(r"Discord.exe --type=utility --utility-sub-type=audio.mojom.AudioService"), "Audio");
        assert_eq!(says(r"Discord.exe --type=utility --utility-sub-type=unzip.mojom.Unzipper"), "Helper");
        assert_eq!(says(r#""C:\Firefox\firefox.exe" -contentproc -isForBrowser -appDir "C:\Firefox\browser" - {a} 4711 tab"#), "Page");
        assert_eq!(says(r#""C:\Firefox\firefox.exe" -contentproc -parentBuildID 2026 - {a} 4711 gpu"#), "Graphics");
        assert_eq!(says(r#""D:\srv\srcds.exe"  -console -game garrysmod  +map gm_construct"#), "-console -game garrysmod +map gm_construct");
        assert_eq!(says(r#""unclosed"#), "");
        assert_eq!(says(""), "");
    }
}
