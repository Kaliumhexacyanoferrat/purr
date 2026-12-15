use anyhow::{bail, Context, Result};
use std::path::Path;
use std::process::{Command, Stdio};

/// Build the editor argv from a template like `zed {file}:{line}`.
pub fn command_line(template: &str, file: &Path, line: u32) -> Result<Vec<String>> {
    let parts = shlex::split(template).context("editor command has unbalanced quotes")?;
    if parts.is_empty() {
        bail!("editor command is empty");
    }
    let file_s = file.to_string_lossy();
    let has_file = parts.iter().any(|p| p.contains("{file}"));
    let mut argv: Vec<String> = parts
        .iter()
        .map(|p| p.replace("{file}", &file_s).replace("{line}", &line.to_string()))
        .collect();
    if !has_file {
        argv.push(file_s.into_owned());
    }
    Ok(argv)
}

/// Launch the editor detached from purr's terminal. Terminal editors (vim,
/// helix…) need wrapping in a terminal, e.g. `kitty nvim +{line} {file}`.
pub fn open(template: &str, file: &Path, line: u32, cwd: &Path) -> Result<()> {
    let argv = command_line(template, file, line)?;
    let mut child = Command::new(&argv[0])
        .args(&argv[1..])
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("failed to start `{}`", argv[0]))?;
    // Reap it so we don't leave a zombie behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn substitutes_placeholders() {
        let argv = command_line("zed {file}:{line}", Path::new("/r/a b.rs"), 7).unwrap();
        assert_eq!(argv, ["zed", "/r/a b.rs:7"]);
        let argv = command_line("code -g", Path::new("/r/x.rs"), 1).unwrap();
        assert_eq!(argv, ["code", "-g", "/r/x.rs"]);
    }
}
