//! DeepSeek Harness: Loom's MCP server as a plugin entry in the harness'
//! YAML patch list.
//!
//! The harness reads its plugins from a patch tree: the profile's own patch
//! and, above it, the machine-local patch in the harness home
//! (`~/.dsh/cordis.patch.yml`), which every profile reads. Loom writes its
//! entry there, in a block it owns, so the user's own preferences, and the
//! comments around them, stay as they are.

use std::path::Path;

use crate::error::{Context, Error, Result};
use crate::fsx;

use super::{McpCommand, SERVER};

/// The plugin that connects the harness to an MCP server.
const MCP_CLIENT: &str = "@deepseek-ai/dsh-mcp-client";

/// Where Loom's block starts in the patch file.
const START: &str = "# >>> loom (managed by Loom) >>>";

/// Where Loom's block ends in the patch file.
const END: &str = "# <<< loom (managed by Loom) <<<";

/// How long a tool call may take, in milliseconds. The harness gives a tool
/// a minute; installing a big mod takes longer.
const TOOL_CALL_TIMEOUT_MS: u32 = 300_000;

/// Whether Loom's MCP server is registered in the harness' patch file.
pub fn is_registered(path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(path) else { return false };
    has_block(&text) || has_foreign_entry(&text)
}

/// Writes Loom's entry into the harness' patch file, replacing the one Loom
/// wrote before.
pub fn write(path: &Path, mcp: &McpCommand) -> Result<()> {
    let text = read(path)?;
    if has_foreign_entry(&text) {
        return Err(Error::invalid(format!(
            "{} already has a Loom entry that Loom didn't write; the harness would load two servers \
             under the same name — delete that entry by hand and try again",
            path.display()
        )));
    }
    let merged = merge(&text, &block(mcp));
    fsx::write_atomic(path, merged.as_bytes()).ctx(|| format!("writing {}", path.display()))
}

/// Takes Loom's entry out of the harness' patch file. Whether there was one
/// to take out.
pub fn remove(path: &Path) -> Result<bool> {
    let text = read(path)?;
    if let Some(stripped) = strip(&text) {
        fsx::write_atomic(path, stripped.as_bytes()).ctx(|| format!("writing {}", path.display()))?;
        return Ok(true);
    }
    if has_foreign_entry(&text) {
        return Err(Error::invalid(format!(
            "{} has a Loom entry that Loom didn't write; delete it by hand",
            path.display()
        )));
    }
    Ok(false)
}

/// The patch file, empty when it isn't there yet.
fn read(path: &Path) -> Result<String> {
    match std::fs::read_to_string(path) {
        Ok(t) => Ok(t),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(Error::Io { context: format!("reading {}", path.display()), source: e }),
    }
}

/// Loom's entry, as a patch that adds the MCP client plugin.
fn block(mcp: &McpCommand) -> String {
    let mut lines = vec![
        START.to_owned(),
        "- insert:".to_owned(),
        format!("    - id: {}", quote(SERVER)),
        format!("      name: {}", quote(MCP_CLIENT)),
        "      config:".to_owned(),
        format!("        serverName: {}", quote(SERVER)),
        "        transport: stdio".to_owned(),
        format!("        command: {}", quote(&mcp.command.display().to_string())),
        "        args:".to_owned(),
    ];
    for a in &mcp.args {
        lines.push(format!("          - {}", quote(a)));
    }
    if !mcp.env.is_empty() {
        lines.push("        env:".to_owned());
        for (k, v) in &mcp.env {
            lines.push(format!("          {}: {}", key(k), quote(v)));
        }
    }
    lines.push(format!("        toolCallTimeoutMs: {TOOL_CALL_TIMEOUT_MS}"));
    lines.push(END.to_owned());
    lines.join("\n") + "\n"
}

/// A YAML scalar in single quotes: a plain one would read `C:\Users\me` as
/// something else, and a `'` inside a name has to be doubled.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

/// A mapping key: bare when YAML reads it as a plain scalar, quoted
/// otherwise.
fn key(k: &str) -> String {
    let plain = !k.is_empty()
        && k.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    if plain { k.to_owned() } else { quote(k) }
}

/// Puts Loom's block in `text`: replacing the one Loom wrote before, in its
/// place, or appending it at the end.
fn merge(text: &str, block: &str) -> String {
    let eol = eol(text);
    // The block goes in with the line ending the file uses.
    let block = block.replace('\n', eol);
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = Vec::new();
    let mut placed = false;
    let mut i = 0;
    while i < lines.len() {
        if lines[i].trim_end() == START {
            // Loom's own block: drop it, and put the new one in its place.
            while i < lines.len() && lines[i].trim_end() != END {
                i += 1;
            }
            i += 1;
            if !placed {
                out.push(block.trim_end().to_owned());
                placed = true;
            }
            continue;
        }
        out.push(lines[i].to_owned());
        i += 1;
    }
    if !placed {
        if !out.is_empty() && !out.last().is_some_and(|l| l.trim().is_empty()) {
            out.push(String::new());
        }
        out.push(block.trim_end().to_owned());
    }
    let mut s = out.join(eol);
    s.push_str(eol);
    s
}

/// Takes Loom's block out of `text`, when it has one.
fn strip(text: &str) -> Option<String> {
    let eol = eol(text);
    let lines: Vec<&str> = text.lines().collect();
    let (start, end) = block_lines(&lines)?;
    let mut out: Vec<String> = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if i >= start && i <= end {
            continue;
        }
        out.push((*l).to_owned());
    }
    // The blank line that separated Loom's block from the rest isn't needed
    // any more.
    if start > 0 && out.get(start - 1).is_some_and(|l| l.trim().is_empty()) {
        out.remove(start - 1);
    }
    if out.is_empty() {
        return Some(String::new());
    }
    let mut s = out.join(eol);
    s.push_str(eol);
    Some(s)
}

/// The lines that hold Loom's block, both ends included.
fn block_lines(lines: &[&str]) -> Option<(usize, usize)> {
    let start = lines.iter().position(|l| l.trim_end() == START)?;
    let end = lines.iter().skip(start).position(|l| l.trim_end() == END)? + start;
    Some((start, end))
}

/// Whether the text has Loom's block.
fn has_block(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    block_lines(&lines).is_some()
}

/// Whether the patch file holds a Loom entry Loom didn't write: an `id` or
/// a `serverName` of `loom`, outside Loom's own block. The harness would
/// load two servers under the same name, and the second one fails.
fn has_foreign_entry(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    let block = block_lines(&lines);
    lines.iter().enumerate().any(|(i, line)| {
        if let Some((s, e)) = block
            && i >= s
            && i <= e
        {
            return false;
        }
        mentions_loom(line)
    })
}

/// Whether a line names Loom: `id: loom` or `serverName: loom`, outside a
/// comment.
fn mentions_loom(line: &str) -> bool {
    let line = without_comment(line);
    for key in ["id:", "serverName:"] {
        let mut from = 0;
        while let Some(i) = line[from..].find(key) {
            let i = from + i;
            let v = line[i + key.len()..].trim_start();
            let v = v.trim_end_matches(['\'', '"', ',', '}', ']']);
            let v = v.trim_matches(['\'', '"']).trim();
            if v == SERVER {
                return true;
            }
            from = i + key.len();
        }
    }
    false
}

/// A line without its comment: everything up to the first `#` that isn't
/// inside a quoted string.
fn without_comment(line: &str) -> &str {
    let mut quote: Option<char> = None;
    for (i, c) in line.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '#' => return &line[..i],
            _ => {}
        }
    }
    line
}

/// The line ending the file uses.
fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") { "\r\n" } else { "\n" }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn cmd() -> McpCommand {
        McpCommand {
            command: PathBuf::from(r"C:\Program Files\Loom\loom.exe"),
            args: vec!["mcp".into()],
            env: vec![("LOOM_HOME".into(), r"D:\Mods".into())],
        }
    }

    #[test]
    fn the_entry_says_what_the_harness_needs() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("cordis.patch.yml");
        write(&path, &cmd()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("- insert:"), "{text}");
        assert!(text.contains("name: '@deepseek-ai/dsh-mcp-client'"), "{text}");
        assert!(text.contains("serverName: 'loom'"), "{text}");
        assert!(text.contains("transport: stdio"), "{text}");
        assert!(text.contains(r"command: 'C:\Program Files\Loom\loom.exe'"), "{text}");
        assert!(text.contains("- 'mcp'"), "{text}");
        assert!(text.contains(r"LOOM_HOME: 'D:\Mods'"), "{text}");
        assert!(is_registered(&path));
    }

    #[test]
    fn the_users_own_preferences_survive() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("cordis.patch.yml");
        let own = "# my own preferences\n- insert:\n    - id: 'other'\n      name: '@deepseek-ai/dsh-something'\n";
        std::fs::write(&path, own).unwrap();
        write(&path, &cmd()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# my own preferences"), "{text}");
        assert!(text.contains("id: 'other'"), "{text}");

        // Setting up again replaces Loom's own block, and only that.
        write(&path, &cmd()).unwrap();
        let again = std::fs::read_to_string(&path).unwrap();
        assert_eq!(again.matches("dsh-mcp-client").count(), 1, "{again}");
        assert!(again.starts_with("# my own preferences"), "{again}");
    }

    #[test]
    fn an_entry_loom_did_not_write_is_not_doubled() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("cordis.patch.yml");
        std::fs::write(&path, "- insert:\n    - id: 'loom'\n      name: '@deepseek-ai/dsh-mcp-client'\n").unwrap();
        assert!(is_registered(&path));
        assert!(write(&path, &cmd()).is_err(), "a second server under the same name would fail");
        assert!(remove(&path).is_err(), "the entry isn't Loom's to take out");
    }

    #[test]
    fn removing_takes_the_block_out() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("cordis.patch.yml");
        let own = "# my own preferences\n- insert:\n    - id: 'other'\n";
        std::fs::write(&path, own).unwrap();
        write(&path, &cmd()).unwrap();
        assert!(remove(&path).unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, own, "the rest of the file stays as it was");
        assert!(!is_registered(&path));
    }

    #[test]
    fn a_file_with_windows_line_endings_keeps_them() {
        let t = tempfile::tempdir().unwrap();
        let path = t.path().join("cordis.patch.yml");
        std::fs::write(&path, "# mine\r\n").unwrap();
        write(&path, &cmd()).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("# mine\r\n"), "{text:?}");
        assert!(!text.replace("\r\n", "").contains('\n'), "no bare line feed: {text:?}");
    }

    #[test]
    fn a_commented_out_entry_is_not_an_entry() {
        assert!(!mentions_loom("# id: 'loom'"));
        assert!(mentions_loom("    - id: 'loom'"));
        assert!(mentions_loom("        serverName: loom"));
        assert!(!mentions_loom("    - id: 'loom-mcp'"));
    }
}
