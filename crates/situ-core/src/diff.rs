//! Pure unified diff generation for human inspection of non-sensitive text.

use std::fmt::Write as _;

const MAX_DIFF_LINES: usize = 2000;

fn diff_ops<'a>(old_lines: &[&'a str], new_lines: &[&'a str]) -> Vec<(char, &'a str)> {
    // Trim common prefix and suffix to keep DP small on large mostly-unchanged files.
    let prefix = old_lines
        .iter()
        .zip(new_lines)
        .take_while(|(x, y)| x == y)
        .count();
    let suffix = old_lines[prefix..]
        .iter()
        .rev()
        .zip(new_lines[prefix..].iter().rev())
        .take_while(|(x, y)| x == y)
        .count();

    let a_mid = &old_lines[prefix..old_lines.len() - suffix];
    let b_mid = &new_lines[prefix..new_lines.len() - suffix];

    let mut ops = Vec::with_capacity(old_lines.len() + new_lines.len());
    for line in &old_lines[..prefix] {
        ops.push((' ', *line));
    }

    let old_len = a_mid.len();
    let new_len = b_mid.len();
    let mut dp = vec![0u32; (old_len + 1) * (new_len + 1)];
    for i in (0..old_len).rev() {
        for j in (0..new_len).rev() {
            dp[i * (new_len + 1) + j] = if a_mid[i] == b_mid[j] {
                dp[(i + 1) * (new_len + 1) + (j + 1)] + 1
            } else {
                dp[(i + 1) * (new_len + 1) + j].max(dp[i * (new_len + 1) + (j + 1)])
            };
        }
    }

    let (mut i, mut j) = (0usize, 0usize);
    while i < old_len && j < new_len {
        if a_mid[i] == b_mid[j] {
            ops.push((' ', a_mid[i]));
            i += 1;
            j += 1;
        } else if dp[(i + 1) * (new_len + 1) + j] >= dp[i * (new_len + 1) + (j + 1)] {
            ops.push(('-', a_mid[i]));
            i += 1;
        } else {
            ops.push(('+', b_mid[j]));
            j += 1;
        }
    }
    while i < old_len {
        ops.push(('-', a_mid[i]));
        i += 1;
    }
    while j < new_len {
        ops.push(('+', b_mid[j]));
        j += 1;
    }

    for line in &old_lines[old_lines.len() - suffix..] {
        ops.push((' ', *line));
    }

    ops
}

/// Produce a standard unified diff between `old` and `new`, or `None` when equal.
#[must_use]
pub fn unified(
    old_label: &str,
    new_label: &str,
    old: &str,
    new: &str,
    context: usize,
) -> Option<String> {
    if old == new {
        return None;
    }
    let old_lines: Vec<&str> = old.lines().collect();
    let new_lines: Vec<&str> = new.lines().collect();
    if old_lines.len() > MAX_DIFF_LINES || new_lines.len() > MAX_DIFF_LINES {
        return Some(format!(
            "--- {old_label}\n+++ {new_label}\n@@ diff omitted: {} lines -> {} lines (exceeds {} line limit) @@\n",
            old_lines.len(),
            new_lines.len(),
            MAX_DIFF_LINES
        ));
    }

    let ops = diff_ops(&old_lines, &new_lines);

    // Track 1-based line numbers for each op so hunk headers are exact.
    let mut indexed = Vec::with_capacity(ops.len());
    let (mut old_ln, mut new_ln) = (1usize, 1usize);
    for (tag, text) in ops {
        indexed.push((tag, text, old_ln, new_ln));
        match tag {
            ' ' => {
                old_ln += 1;
                new_ln += 1;
            }
            '-' => old_ln += 1,
            '+' => new_ln += 1,
            _ => unreachable!(),
        }
    }

    let changed: Vec<usize> = indexed
        .iter()
        .enumerate()
        .filter_map(|(idx, (tag, ..))| (*tag != ' ').then_some(idx))
        .collect();

    let mut out = format!("--- {old_label}\n+++ {new_label}\n");
    if changed.is_empty() {
        // Only trailing newline or CRLF/LF difference.
        out.push_str("@@ line endings or trailing newline changed @@\n");
        return Some(out);
    }

    let mut hunks: Vec<(usize, usize)> = Vec::new();
    for idx in changed {
        let start = idx.saturating_sub(context);
        let end = (idx + context + 1).min(indexed.len());
        if let Some(last) = hunks.last_mut()
            && start <= last.1
        {
            last.1 = last.1.max(end);
        } else {
            hunks.push((start, end));
        }
    }

    for (start, end) in hunks {
        let slice = &indexed[start..end];
        let old_count = slice.iter().filter(|(t, ..)| *t != '+').count();
        let new_count = slice.iter().filter(|(t, ..)| *t != '-').count();
        let old_start = if old_count == 0 {
            slice[0].2.saturating_sub(1)
        } else {
            slice[0].2
        };
        let new_start = if new_count == 0 {
            slice[0].3.saturating_sub(1)
        } else {
            slice[0].3
        };
        let _ = writeln!(
            out,
            "@@ -{old_start},{old_count} +{new_start},{new_count} @@"
        );

        for (tag, line, ..) in slice {
            out.push(*tag);
            out.push_str(line);
            out.push('\n');
        }
    }

    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn emits_minimal_unified_hunks_and_none_for_equal() -> anyhow::Result<()> {
        assert!(unified("a", "b", "same\n", "same\n", 3).is_none());
        let diff = unified("repo", "local", "a\nb\nc\n", "a\nB\nc\n", 1)
            .ok_or_else(|| anyhow::anyhow!("expected a unified diff"))?;
        assert!(diff.contains("--- repo\n+++ local\n"));
        assert!(diff.contains("@@ -1,3 +1,3 @@\n a\n-b\n+B\n c\n"));
        Ok(())
    }
}
