use std::fs::File;
use std::io::Read;
use std::path::Path;

use crate::date::{deadline, Date};
use crate::version::{Constraint, COMPARATORS};

/// What triggered a finding, and its outcome. `written` preserves the
/// source text exactly (not normalized) on every variant, so output can
/// quote the tag as the author wrote it. Carrying each variant's data
/// directly (rather than a parallel `Trigger` enum) makes the pairing
/// compile-time: there's no way to construct, say, an `Overdue` without a
/// `deadline`, or a `VersionReached` that also carries a `Constraint`.
pub enum Kind {
    Overdue {
        written: String,
        deadline: Date,
    },
    /// Due within the warn window, not yet overdue.
    DueSoon {
        written: String,
        deadline: Date,
    },
    /// Impossible date, e.g. 2026-02-30.
    InvalidDate {
        written: String,
    },
    /// Due after the warn window. Produced only under `--all`, as a tag
    /// record rather than a finding.
    DatePending {
        written: String,
        deadline: Date,
    },
    /// A syntactically valid constraint whose satisfaction the scanner
    /// can't judge: it doesn't know the project's current version. main.rs
    /// resolves these once, after the scan, into `VersionReached` or drops
    /// the finding entirely when not yet satisfied. Only `--all` keeps the
    /// rest, and they render as tags: pending when a current version was
    /// resolved, unchecked when none could be.
    VersionPending {
        written: String,
        constraint: Constraint,
    },
    /// The current version satisfies a version constraint.
    VersionReached {
        written: String,
    },
    /// A version-shaped trigger that can't be acted on: bad syntax, a
    /// missing `v` marker (`2.0`, `>=2.0`), or an unsupported comparator
    /// (`<`, `<=`, `=`, `==`, `^`, `~`).
    InvalidTrigger {
        written: String,
    },
    /// A syntactically valid issue reference whose state the scanner can't
    /// judge, for the same reason as `VersionPending`: answering needs the
    /// network, which the scanner never touches. main.rs resolves these
    /// after the scan into `IssueClosed`, `IssueError`, or a dropped
    /// finding. Under `--all` the ones left unresolved (offline, or no
    /// answer) render as unchecked tags.
    IssuePending {
        written: String,
        reference: crate::issue::Reference,
    },
    /// Checked online and still open. Produced only under `--all`.
    IssueOpen {
        written: String,
    },
    /// The referenced issue or pull request is no longer open. `state` is
    /// the word to print (`closed`, `merged`); the close reason is never
    /// requested, so it is never rendered.
    IssueClosed {
        written: String,
        state: &'static str,
        url: String,
    },
    /// An issue trigger that can't be acted on: unusable syntax, or a
    /// reference this run couldn't resolve (unknown repo, no access, no git
    /// remote). Both carry their own explanation, since unlike the version
    /// forms there is no single remedy to name.
    IssueError {
        written: String,
        detail: String,
    },
}

pub struct Finding {
    pub file: String,
    pub line: usize,
    pub kind: Kind,
    pub message: String,
}

pub struct ScanCtx<'a> {
    pub today: Date,
    /// Inclusive upper bound for DueSoon findings (today + warn window).
    /// None disables warn-ahead.
    pub warn_until: Option<Date>,
    /// Tags to match, in priority order. Never empty. Matching is
    /// case-insensitive regardless of the case stored here.
    pub tags: &'a [String],
    /// `--all`: report dates beyond the warn window as `DatePending`.
    pub all: bool,
}

/// Extracts `(date, message)` for the first matching tag in `line`,
/// case-insensitive: `@todo-by 2999-12-31 message`, `TODO-BY: 2999-09 -
/// message`, etc. A thin wrapper over [`match_line_from`] starting at
/// position 0, kept so existing single-trigger tests don't need to change
/// shape.
#[cfg(test)]
pub fn match_line<'a>(line: &'a str, tags: &[String]) -> Option<(&'a str, String)> {
    match_line_from(line, 0, tags, &tag_firsts(tags))
        .map(|(written, message, _end)| (written, message))
}

/// Lowercased first byte of each tag: the per-byte fast-reject set for
/// [`match_line_from`]. Built once per file, not per line or per byte.
fn tag_firsts(tags: &[String]) -> Vec<u8> {
    tags.iter()
        .filter_map(|t| t.as_bytes().first())
        .map(u8::to_ascii_lowercase)
        .collect()
}

/// Finds the next matching tag in `line` at or after absolute byte offset
/// `start`, returning `(written span, message, end)` where `end` is the
/// absolute offset just past the consumed trigger span. Tries `tags` in
/// order at each scan position; the first tag that yields a full match
/// (tag text, word boundary, and a date or version span) wins.
///
/// `start` is always an offset into the ORIGINAL `line`, never into a
/// re-sliced suffix: `scan_text` resumes a line by calling this again with
/// a later `start`, not by slicing `line` down to `&line[start..]`. That
/// distinction matters because the word-boundary check below reads
/// `bytes[i - 1]`, the byte immediately before a candidate match; slicing
/// would lose that left-context at the slice boundary and could let a
/// second trigger match mid-identifier right after the first one ends.
fn match_line_from<'a>(
    line: &'a str,
    start: usize,
    tags: &[String],
    firsts: &[u8],
) -> Option<(&'a str, String, usize)> {
    let bytes = line.as_bytes();
    let n = bytes.len();
    let mut i = start;
    while i < n {
        // Fast reject first: this loop runs for every byte of every scanned
        // file, so nothing heavier than a first-byte comparison may sit on
        // the common path (v0.1 had this shape; losing it cost ~25% wall
        // time on real corpora).
        if !firsts.contains(&bytes[i].to_ascii_lowercase()) {
            i += 1;
            continue;
        }
        // word boundary: don't match inside identifiers. Independent of
        // which tag is tried, so check once per position.
        if i > 0 {
            let prev = bytes[i - 1];
            if prev.is_ascii_alphanumeric() || prev == b'-' || prev == b'_' {
                i += 1;
                continue;
            }
        }
        // Try every tag at this position, not just the first textual match:
        // with tags = ["fixme", "fixme-by"], "fixme" matches textually on a
        // "fixme-by 2026-..." line but fails to extend, and only "fixme-by"
        // yields the full match.
        for tag in tags {
            let tag_bytes = tag.as_bytes();
            if i + tag_bytes.len() > n
                || !bytes[i..i + tag_bytes.len()].eq_ignore_ascii_case(tag_bytes)
            {
                continue;
            }
            let mut j = i + tag_bytes.len();
            if j < n && bytes[j] == b':' {
                j += 1;
            }
            let ws_start = j;
            while j < n && (bytes[j] == b' ' || bytes[j] == b'\t') {
                j += 1;
            }
            if j == ws_start {
                continue;
            }
            if let Some(end) = parse_issue_span(bytes, j) {
                return Some((&line[j..end], clean_message(&line[end..]), end));
            }
            if let Some(end) = parse_bare_span(bytes, j) {
                return Some((&line[j..end], clean_message(&line[end..]), end));
            }
            if let Some(end) = parse_version_span(bytes, j) {
                return Some((&line[j..end], clean_message(&line[end..]), end));
            }
        }
        // Advancing by one byte is safe: positions inside a just-rejected
        // token fail the word-boundary check above.
        i += 1;
    }
    None
}

/// Returns the end of the comparator-less token at `start`, or None when
/// the tag has neither a date nor a `v`-marked version. The two forms
/// overlap enough (`2026-09` against `v2026.01`) that one span parser
/// covers both; `classify` splits them apart afterwards.
///
/// Matching is deliberately wider than what actually validates. This
/// commits on an optional `v`/`V` marker, a run of digits, then either a
/// `.` separator (`2.0`, `2026.01`), a `-` separator after exactly four
/// digits (a date: `2026-09`), or exactly four digits followed by
/// anything. Several of those shapes are no longer legal triggers at all,
/// since a version now needs the `v` marker and a date needs dashes. They
/// are matched anyway so `classify` can report them: an unmarked `2.0` or
/// a lone `2026` is far more likely a tag written the old way than prose,
/// and the entire point of the marker rule is that such a tag gets an
/// error rather than silence. A tag followed by `2 things`, `12345`, or
/// `12345-06` stays a non-match, the last one keeping five-digit years
/// out of the date path exactly as the four-digit gate used to.
///
/// The `v` marker waives the separator rule entirely (`v2026` and `v2` are
/// versions) because it already rules out a date: nothing in the date
/// syntax starts with a letter. It must be followed by a digit, so prose
/// like `todo-by version 2` still doesn't match. An uppercase `V` is
/// recognized here but rejected downstream, on purpose: `V2.0` is not
/// valid syntax, and matching it means saying so out loud (with the
/// lowercase spelling as the remedy) instead of skipping the tag as if it
/// were prose.
///
/// The whole contiguous token is then consumed (the union of the date and
/// version charsets) so malformed input like `2026/01/05`, `2026-`,
/// `2026-09x`, or `2026.0_rc` reaches its validator intact: truncating to
/// a valid-looking prefix would silently postpone a deadline or weaken a
/// constraint. `trim_trailing_html_comment_dashes` then excludes an
/// immediately-following HTML comment closer's two hyphens from the token.
fn parse_bare_span(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start;
    let prefixed = bytes.get(j).is_some_and(|&b| matches!(b, b'v' | b'V'));
    if prefixed {
        j += 1;
    }
    let digits_start = j;
    while bytes.get(j).is_some_and(u8::is_ascii_digit) {
        j += 1;
    }
    let digits = j - digits_start;
    if digits == 0 {
        return None;
    }
    if !prefixed {
        match bytes.get(j) {
            Some(b'.') => {}
            Some(b'-') if digits == 4 => {}
            _ if digits == 4 => {}
            _ => return None,
        }
    }
    while bytes.get(j).is_some_and(|&b| {
        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'/' | b'.' | b'+' | b'_')
    }) {
        j += 1;
    }
    Some(trim_trailing_html_comment_dashes(bytes, j))
}

/// Returns the end of the `comparator + version` token at `start`, or None
/// when there's no recognized comparator here, or it isn't followed by a
/// version-like token: past any spaces, the next byte, and its optional
/// `v`/`V` prefix, must be an ASCII digit. That guards prose like
/// `todo-by > out.txt` or `todo-by <PATHS>` from matching at all, which is
/// as far as the guard goes: a digit after a comparator always commits,
/// because the comparator itself is the thing that says "version", and a
/// tag carrying one is answered rather than dropped.
///
/// The `v` marker is NOT required to match here, only to validate: an
/// unmarked `>=2.0` is matched and handed to `classify`, which reports it
/// with the marked spelling as the remedy. Requiring the marker at match
/// time would drop the most common way to get this wrong on the floor
/// without a word.
///
/// Once a comparator commits, the version part is consumed whole (same
/// rationale as dates): `>=v2.x` must reach `version::Constraint::parse`
/// intact and be reported invalid, not truncated to a valid-looking
/// `>=v2`. `_` and `/` are included alongside `.`, `-`, `+` in the
/// consumed charset for the same reason: `>=v2.0_rc.1` and `>=v2.0/3.0`
/// must reach the validator whole, not get cut to a valid-looking `>=v2.0`
/// whose discarded tail silently weakened the constraint.
///
/// Non-ASCII bytes deliberately end the span instead: `>=v2.0完了` is a
/// constraint followed by a message, the same way `2026-09-01完了` is a
/// date followed by one, so a language that doesn't space after the
/// trigger still works.
fn parse_version_span(bytes: &[u8], start: usize) -> Option<usize> {
    let cmp_len = COMPARATORS
        .iter()
        .find(|c| bytes[start..].starts_with(c.as_bytes()))?
        .len();
    let mut j = start + cmp_len;
    // `>= 2.0` with a space is how package managers and people write it, so
    // the space is skipped and the spelling then commits on exactly the same
    // rule as the unspaced one. It used to commit on the stricter bare rule
    // instead (a dot, a `v`, or a four-digit year), which quietly made the
    // space change the outcome: `>=2` was reported as an unmarked version
    // while `>= 2` matched nothing at all and vanished. A comparator is
    // already a strong enough signal on its own, which is why the unspaced
    // form has always committed on a lone digit, and a tag whose author
    // typed a comparator has to be answered either way.
    while bytes.get(j).is_some_and(|&b| matches!(b, b' ' | b'\t')) {
        j += 1;
    }
    if bytes.get(j).is_some_and(|&b| matches!(b, b'v' | b'V')) {
        j += 1;
    }
    if !bytes.get(j).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    while bytes.get(j).is_some_and(|&b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_' | b'/')
    }) {
        j += 1;
    }
    Some(trim_trailing_html_comment_dashes(bytes, j))
}

/// Returns the end of an issue reference at `start`, or None when there
/// isn't one. Two shapes commit: `#` followed by an alphanumeric, and an
/// `http://` or `https://` URL.
///
/// The `#` must be followed by a digit, so `todo-by # note` and
/// `todo-by #cleanup` stay prose and are skipped the way any unrecognized
/// trigger always has been.
/// Once it commits the whole token is consumed (`#12x`, `#0`) rather than
/// truncated to a valid-looking prefix, for the same reason dates and
/// versions are: a truncated `#12x` would resolve to issue 12 and report on
/// the wrong ticket, which is worse than an error naming the typo.
///
/// A URL runs to whitespace, minus a trailing `*/`, minus trailing sentence
/// punctuation, and minus an HTML comment closer. `<` and `>` end the span
/// outright since neither is legal unescaped in a URL, which is what lets
/// the closer be recognized at all. A URL written mid-prose is far more
/// often followed by a period than by a path segment ending in one.
fn parse_issue_span(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start;
    if bytes.get(j) == Some(&b'#') {
        // A digit, not any alphanumeric: `#cleanup` is a word somebody wrote
        // after a tag, and committing on it would report every
        // `TODO: #cleanup` in a project that matches on `todo`. `#12x` still
        // commits, because it starts with a digit, and is still reported.
        if !bytes.get(j + 1).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        j += 1;
        // `/` is in the charset so `#123/456` reaches the validator whole
        // and is reported, rather than being cut to a valid-looking `#123`
        // that fires on the wrong issue with `/456` left as the message.
        while bytes
            .get(j)
            .is_some_and(|&b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/'))
        {
            j += 1;
        }
        // `.` is inside the charset above so a typo like `#1.2` reaches its
        // validator whole, but a trailing one is sentence punctuation, not
        // part of the reference: `#123. drop the shim` must resolve issue
        // 123, not report `#123.` as unusable. Same rule as the URL branch.
        //
        // The closer comes off FIRST, because removing it is what turns the
        // period into a trailing character at all. In `#123.-->` the token
        // ends `.--`, so a punctuation pass run first sees the `-` and does
        // nothing; the closer then goes and leaves `#123.`, which fails to
        // parse. Closer first leaves `#123.`, and the punctuation pass
        // finishes the job.
        let j = trim_trailing_html_comment_dashes(bytes, j);
        return Some(trim_trailing_sentence_punctuation(bytes, start, j));
    }
    let scheme = |prefix: &[u8]| {
        bytes.len() >= j + prefix.len() && bytes[j..j + prefix.len()].eq_ignore_ascii_case(prefix)
    };
    if !(scheme(b"https://") || scheme(b"http://")) {
        return unsupported_reference_span(bytes, start);
    }
    while bytes
        .get(j)
        .is_some_and(|&b| b.is_ascii() && !b.is_ascii_whitespace() && !matches!(b, b'<' | b'>'))
    {
        j += 1;
    }
    if bytes[start..j].ends_with(b"*/") {
        j -= 2;
    }
    // Closer first, punctuation second: see the `#` branch above. Reversed,
    // a URL written `.../issues/7.-->` keeps the period the closer was
    // hiding, fails to parse, and (since a URL is not a marker) vanishes
    // with no finding at all.
    let j = trim_trailing_html_comment_dashes(bytes, j);
    let end = trim_trailing_sentence_punctuation(bytes, start, j);
    // Unlike `#`, a URL is not a marker: it carries no signal that its
    // author meant a trigger at all. Prose mentioning the tag next to a
    // link is common (this repository's own Homebrew formula documents
    // `brew tap alies-dev/todo-by https://github.com/alies-dev/todo-by`),
    // so a URL commits only when it is genuinely an issue or pull-request
    // URL (GitHub's, or another tracker's, which is then reported as
    // unsupported), and anything else stays prose. The `#` form keeps the
    // opposite rule and reports its typos, because there the marker already
    // said a trigger was intended.
    let span = std::str::from_utf8(&bytes[start..end]).ok()?;
    crate::issue::is_tracker_url(span).then_some(end)
}

/// Returns the end of a reference written in a spelling this tool does not
/// accept (`owner/repo#123`, `repo#123`, `GH-123`), or None when the token
/// carries no issue marker at all.
///
/// These commit for the same reason a malformed date does: `#` with a digit
/// behind it says the author meant a trigger, so the tag earns an error
/// naming the accepted spelling instead of vanishing into prose. GitHub
/// autolinks `owner/repo#123` and `GH-123`, and phpstan-todo-by takes
/// `repo#123`, so people type all three.
///
/// The marker requirement is what keeps this from becoming a plain-TODO
/// linter. Tags are configurable, so a project may match on `todo`, and
/// committing on any unrecognized token would then report every `TODO:`
/// comment in the tree.
fn unsupported_reference_span(bytes: &[u8], start: usize) -> Option<usize> {
    let mut j = start;
    while bytes.get(j).is_some_and(|&b| {
        b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'/' | b'#')
    }) {
        j += 1;
    }
    let token = std::str::from_utf8(&bytes[start..j]).ok()?;
    if !crate::issue::looks_like_reference(token) {
        return None;
    }
    let j = trim_trailing_html_comment_dashes(bytes, j);
    Some(trim_trailing_sentence_punctuation(bytes, start, j))
}

/// Gives back punctuation that ends a sentence rather than the trigger, so
/// a reference written mid-prose (`#123. drop the shim`, or a URL followed
/// by a comma) keeps its meaning. Never trims past `start`, so a span made
/// entirely of punctuation cannot appear.
fn trim_trailing_sentence_punctuation(bytes: &[u8], start: usize, mut end: usize) -> usize {
    while end > start
        && matches!(
            bytes[end - 1],
            b'.' | b',' | b';' | b':' | b'!' | b')' | b'"' | b'\''
        )
    {
        end -= 1;
    }
    end
}

/// Both `-` and `.` sit in the date and version charsets above, so a
/// trigger written just before an HTML comment closer (a tag reading
/// `2026-09-01-->` or `>=2.0-->`, no space before `-->`) would
/// otherwise eat the closer's two hyphens into the span itself, producing
/// a bogus trailing `--` (an InvalidDate false positive, or a version
/// pre-release of `-`). If the just-consumed span ends with `--` and the
/// very next byte is `>`, back `end` off by 2 so those hyphens stay
/// outside the trigger; a genuine trailing `--` NOT followed by `>` (real
/// content, not a comment closer) is left untouched.
fn trim_trailing_html_comment_dashes(bytes: &[u8], end: usize) -> usize {
    if end >= 2 && &bytes[end - 2..end] == b"--" && bytes.get(end) == Some(&b'>') {
        end - 2
    } else {
        end
    }
}

fn clean_message(rest: &str) -> String {
    // One separator comes off, not a run of them: repeating the strip would
    // eat the leading dashes of a message like `- --remove-old-flag`, which
    // is content, not punctuation. The HTML comment closer is tried on both
    // sides of it because the span parsers can hand back either order
    // (`#123.--> t` leaves ".--> t", `#123--> t` leaves "--> t").
    let strip_closer = |msg: &str| -> String {
        msg.strip_prefix("-->")
            .unwrap_or(msg)
            .trim_start()
            .to_string()
    };
    let mut msg = strip_closer(rest.trim_start());
    // `)` and `;` are in the set because the span parsers give those back
    // to the message the same way they give back a period.
    if let Some(stripped) = msg.strip_prefix(['-', ':', '.', ',', ';', ')']) {
        msg = stripped.trim_start().to_string();
    }
    let mut msg = strip_closer(&msg);
    for closer in ["*/", "-->", "#}", "}}"] {
        if let Some(stripped) = msg.strip_suffix(closer) {
            msg = stripped.to_string();
        }
    }
    msg.trim().to_string()
}

/// Leading bytes a file is judged by. Same window whatever the source, so
/// a file and the identical bytes piped in on stdin classify alike.
const BINARY_PREFIX: usize = 8 * 1024;

/// Whether content reads as binary: a NUL byte within the first
/// [`BINARY_PREFIX`] bytes. Takes whatever the caller holds rather than a
/// pre-trimmed prefix, and takes the window itself, so the rule does not
/// depend on how much of the source happens to be in hand.
fn is_binary(content: &[u8]) -> bool {
    content.iter().take(BINARY_PREFIX).any(|&b| b == 0)
}

/// Reads `source` far enough to classify it, and on to the end only once
/// it reads as text. `None` is binary, and says more than "no findings":
/// nothing past the prefix was ever requested.
///
/// Generic over `Read` rather than written straight into [`scan_file`] so
/// that claim can be tested. A test that can only see findings cannot tell
/// this apart from reading the whole file and discarding it, which is
/// exactly what this replaces. The specialized `read_to_end` a `File`
/// carries survives the indirection, since `Read for &mut R` forwards to
/// it.
fn read_if_text<R: Read>(source: &mut R) -> std::io::Result<Option<Vec<u8>>> {
    let mut content = Vec::with_capacity(BINARY_PREFIX);
    source
        .by_ref()
        .take(BINARY_PREFIX as u64)
        .read_to_end(&mut content)?;
    if is_binary(&content) {
        return Ok(None);
    }
    // A prefix that came back short means `read_to_end` saw the source
    // signal EOF, so there is nothing more to ask it for. Bytes appended
    // afterwards are not picked up, which was equally true of the
    // whole-file read this replaces: neither takes a snapshot.
    //
    // Only a source that fills the prefix pays for the second read, so the
    // common case (source files, all smaller than this) does not cost the
    // extra one it looks like it should: nothing here asks for a length,
    // where `fs::read` stats for its capacity hint. No size hint is
    // computed here either, because `File::read_to_end` computes its own
    // once this line is reached, and doing it twice is what the first
    // draft of this got wrong.
    if content.len() == BINARY_PREFIX {
        source.read_to_end(&mut content)?;
    }
    Ok(Some(content))
}

/// Reads `source` and scans it, never reading binary content past the
/// bytes that classify it.
///
/// Peak memory tracks the largest text source rather than the largest
/// one, and that distinction is the whole point: the walker runs one of
/// these per worker, and a tool cache full of multi-gigabyte binaries is
/// exactly the tree where the old read-then-decide order cost the most.
/// Piped input goes through here too, so `cat big.bin | todo-by -` costs
/// the prefix rather than the file. Stopping there leaves the rest of the
/// pipe undrained, which is what `head` does and means the same thing: the
/// writer gets `SIGPIPE`, and under `set -o pipefail` the *pipeline*
/// reports the writer's death even though `todo-by` exited cleanly. Text
/// is always read to the end, so this only reaches a binary source large
/// enough to outlast the pipe buffer. Draining it to keep the writer
/// happy would spend the read this exists to skip.
pub fn scan_reader<R: Read>(
    file_label: &str,
    source: &mut R,
    ctx: &ScanCtx,
    findings: &mut Vec<Finding>,
) -> std::io::Result<()> {
    if let Some(content) = read_if_text(source)? {
        scan_lossy(file_label, &content, ctx, findings);
    }
    Ok(())
}

/// Opens `path` and scans it. One line, but the one the walker calls, and
/// keeping it here is what makes "a file and the identical bytes on
/// stdin behave alike" a fact about the code rather than a convention.
pub fn scan_file(path: &Path, ctx: &ScanCtx, findings: &mut Vec<Finding>) -> std::io::Result<()> {
    scan_reader(
        &path.display().to_string(),
        &mut File::open(path)?,
        ctx,
        findings,
    )
}

/// Decodes lossily, so invalid UTF-8 never aborts a scan, and scans.
fn scan_lossy(file_label: &str, content: &[u8], ctx: &ScanCtx, findings: &mut Vec<Finding>) {
    let text = String::from_utf8_lossy(content);
    scan_text(file_label, &text, ctx, findings);
}

pub fn scan_text(file_label: &str, text: &str, ctx: &ScanCtx, findings: &mut Vec<Finding>) {
    let firsts = tag_firsts(ctx.tags);
    for (idx, line) in text.lines().enumerate() {
        // Every trigger on the line is reported, not just the first: resume
        // right after each match's span rather than stopping there. An
        // earlier trigger's message is the untouched rest of the line, so
        // it may include a later trigger's text verbatim; that's fine, the
        // later trigger still gets its own finding.
        let mut pos = 0;
        while let Some((written, message, end)) = match_line_from(line, pos, ctx.tags, &firsts) {
            if let Some(kind) = classify(written, ctx) {
                findings.push(Finding {
                    file: file_label.to_string(),
                    line: idx + 1,
                    kind,
                    message,
                });
            }
            pos = end;
        }
    }
}

/// Classifies a matched trigger span, or returns None when there's nothing
/// to report (a valid date outside today and the warn window, unless
/// `ctx.all` asks for it).
///
/// Three forms reach here, told apart without re-scanning the line. A span
/// starting with neither a digit nor `v`/`V` came from
/// `parse_version_span`, so it carries a comparator (`>=v2.0`). The rest
/// came from `parse_bare_span`: a `v` marker means a version (`v2026.01`),
/// and without one the span goes to the date parser when its digits run
/// into a `-` or nothing (`2026-09`, `2026`) and to the version parser
/// when they run into a `.` (`2.0`, `2026.01`).
///
/// That last route always ends in a rejection, since
/// `version::Constraint` requires the marker, and that is the point: an
/// unmarked dotted number is exactly the shape that reads as two things at
/// once, so it earns an error naming the marked spelling rather than a
/// guess in either direction. Only `.` is tested, not `-`, so `2025-09.01`
/// and `2025+note.txt` stay on the date path and surface as malformed
/// dates instead of parsing cleanly as a pre-release or as build metadata.
fn classify(written: &str, ctx: &ScanCtx) -> Option<Kind> {
    // Non-empty by construction (both span parsers return >=1 byte spans);
    // indexing stays deliberate so a broken invariant panics loudly instead
    // of silently reclassifying an empty span.
    debug_assert!(!written.is_empty());
    let bytes = written.as_bytes();
    // Issue references are told apart by their own marker, before any of
    // the date/version reasoning below: nothing in either of those forms
    // starts with `#` or a URL scheme. Resolving one needs the network, so
    // like a version constraint it becomes a pending candidate for main.rs.
    if bytes[0] == b'#'
        || bytes
            .get(..4)
            .is_some_and(|b| b.eq_ignore_ascii_case(b"http"))
        || crate::issue::looks_like_reference(written)
    {
        return Some(match crate::issue::Reference::parse(written) {
            Some(reference) => Kind::IssuePending {
                written: written.to_string(),
                reference,
            },
            None => Kind::IssueError {
                written: written.to_string(),
                detail: crate::issue::syntax_help(written),
            },
        });
    }
    let prefixed = matches!(bytes[0], b'v' | b'V');
    let bare = prefixed || bytes[0].is_ascii_digit();
    // For an unmarked span the byte right after the leading digits picks
    // the form, the same byte `parse_bare_span` committed on: `.` routes to
    // the version parser (`2.0`, `2026.01`, which then fail the marker
    // check and are reported), anything else routes to the date parser
    // (`2026-09`, and also `2026`, `2026+x`, `2026/01/05`, which surface as
    // malformed dates). Looking for a dot ANYWHERE instead would send
    // `2025-09.01` and `2025+note.txt` down the version path, where the
    // dot lands in a pre-release or in build metadata; they would be
    // reported as unmarked versions rather than as the malformed dates
    // they are, which names the wrong remedy.
    let dotted_core = written
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .is_some_and(|i| bytes[i] == b'.');
    if bare && !prefixed && !dotted_core {
        return match deadline(written) {
            None => Some(Kind::InvalidDate {
                written: written.to_string(),
            }),
            Some(due) if due <= ctx.today => Some(Kind::Overdue {
                written: written.to_string(),
                deadline: due,
            }),
            Some(due) => match ctx.warn_until {
                Some(w) if due <= w => Some(Kind::DueSoon {
                    written: written.to_string(),
                    deadline: due,
                }),
                _ if ctx.all => Some(Kind::DatePending {
                    written: written.to_string(),
                    deadline: due,
                }),
                _ => None,
            },
        };
    }
    // Warn-ahead never applies here: a future version isn't knowable at
    // scan time, so there's no "due soon" analog. The scanner can't
    // even tell Overdue from not-yet-reached without the current
    // version (which it doesn't have); that's why every valid
    // constraint becomes a VersionPending candidate for main.rs to
    // resolve, unconditionally.
    let parsed = if bare {
        Constraint::parse_bare(written)
    } else {
        Constraint::parse(written)
    };
    Some(match parsed {
        Some(constraint) => Kind::VersionPending {
            written: written.to_string(),
            constraint,
        },
        None => Kind::InvalidTrigger {
            written: written.to_string(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn todo_by() -> Vec<String> {
        tags(&["todo-by"])
    }

    #[test]
    fn matches_common_comment_styles() {
        let todo_by_tags = todo_by();
        let cases = [
            (
                "// @todo-by 2999-12-31 remove feature flag after rollout",
                "2999-12-31",
                "remove feature flag after rollout",
            ),
            (
                "# todo-by 2999-09-01 drop legacy webhook handler",
                "2999-09-01",
                "drop legacy webhook handler",
            ),
            (
                "* @todo-by 2999-10-01 - Alies, remove workaround once upstream fix ships",
                "2999-10-01",
                "Alies, remove workaround once upstream fix ships",
            ),
            (
                "/** @todo-by 2999-04-20 - migrate to v2 API */",
                "2999-04-20",
                "migrate to v2 API",
            ),
            (
                "<!-- TODO-BY: 2999-01 remove IE11 polyfill -->",
                "2999-01",
                "remove IE11 polyfill",
            ),
            (
                "@todo-by 2999-08 - delete deprecated endpoint",
                "2999-08",
                "delete deprecated endpoint",
            ),
            (
                "-- todo-by 2999-03 drop unused index",
                "2999-03",
                "drop unused index",
            ),
            (
                "{# todo-by: 2999-05-05 remove banner after campaign ends #}",
                "2999-05-05",
                "remove banner after campaign ends",
            ),
        ];
        for (line, want_date, want_msg) in cases {
            let (date, msg) =
                match_line(line, &todo_by_tags).unwrap_or_else(|| panic!("no match: {line}"));
            assert_eq!(date, want_date, "date in {line:?}");
            assert_eq!(msg, want_msg, "message in {line:?}");
        }
    }

    #[test]
    fn ignores_lines_without_a_date() {
        let todo_by_tags = todo_by();
        assert_eq!(match_line("todo-by [PATHS]...", &todo_by_tags), None);
        assert_eq!(match_line("plain TODO: fix later", &todo_by_tags), None);
        assert_eq!(match_line("todo-by", &todo_by_tags), None);
        assert_eq!(match_line("todo-by 20261 five digits", &todo_by_tags), None);
        assert_eq!(
            match_line("autodo-by 2999-01-01 not a word boundary", &todo_by_tags),
            None
        );
    }

    #[test]
    fn impossible_dates_still_match_for_reporting() {
        let todo_by_tags = todo_by();
        // built at runtime so scanning this repo doesn't flag the fixture
        let line = format!("// todo-by {} bad", "2999-13-45");
        let (date, _) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(date, "2999-13-45");
    }

    #[test]
    fn sloppy_dates_are_consumed_in_full_not_truncated() {
        let todo_by_tags = todo_by();
        let (date, msg) = match_line("// todo-by 2999-1-5 sloppy", &todo_by_tags).unwrap();
        assert_eq!(date, "2999-1-5");
        assert_eq!(msg, "sloppy");

        // Consumed whole so deadline() reports it invalid instead of the
        // tag silently meaning "2026", i.e. a later deadline.
        let line = format!("// todo-by {} overlong month", "2026-123");
        let (date, _) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(date, "2026-123");
    }

    #[test]
    fn malformed_dates_are_consumed_whole_not_truncated() {
        let todo_by_tags = todo_by();
        // built at runtime so a future dogfood scan doesn't flag the fixtures
        for bad in [
            "2026/01/05",
            "2026.01.05",
            "2026-",
            "2026-09x",
            "2026-1-2-3",
        ] {
            let line = format!("// todo-by {bad} typo");
            let (date, msg) =
                match_line(&line, &todo_by_tags).unwrap_or_else(|| panic!("no match: {line}"));
            assert_eq!(date, bad, "date in {line:?}");
            assert_eq!(msg, "typo", "message in {line:?}");
            assert_eq!(
                crate::date::deadline(date),
                None,
                "{bad:?} must be reported invalid, not truncated to a later deadline"
            );
        }
    }

    #[test]
    fn alias_tags_all_match_alongside_todo_by() {
        let both = tags(&["todo-by", "fixme-by"]);
        let line = format!("// {} 2999-01-01 fix this", "fixme-by");
        let (date, msg) = match_line(&line, &both).unwrap();
        assert_eq!(date, "2999-01-01");
        assert_eq!(msg, "fix this");

        let line = format!("// {} 2999-01-01 fix that", "todo-by");
        let (date, msg) = match_line(&line, &both).unwrap();
        assert_eq!(date, "2999-01-01");
        assert_eq!(msg, "fix that");
    }

    #[test]
    fn tags_without_todo_by_do_not_match_todo_by_lines() {
        let fixme_only = tags(&["fixme-by"]);
        let line = format!("// {} 2999-01-01 not tracked", "todo-by");
        assert_eq!(match_line(&line, &fixme_only), None);
    }

    #[test]
    fn prefix_tag_does_not_shadow_longer_tag() {
        // "fixme" matches textually at the start of "fixme-by" but cannot
        // extend to a date; the longer tag must still win at that position.
        let both = tags(&["fixme", "fixme-by"]);
        let line = format!("// {} 2999-01-01 do it", "fixme-by");
        let (date, msg) = match_line(&line, &both).unwrap();
        assert_eq!(date, "2999-01-01");
        assert_eq!(msg, "do it");

        // And the shorter tag still works on its own lines.
        let line = format!("// {} 2999-01-01 short tag", "fixme");
        let (date, _) = match_line(&line, &both).unwrap();
        assert_eq!(date, "2999-01-01");
    }

    #[test]
    fn alias_tags_stay_word_boundary_safe() {
        let both = tags(&["todo-by", "fixme-by"]);
        let line = format!("// prefix-{} 2999-01-01 not a boundary", "fixme-by");
        assert_eq!(match_line(&line, &both), None);
    }

    fn ctx<'a>(today: Date, warn_until: Option<Date>, tags: &'a [String]) -> ScanCtx<'a> {
        ScanCtx {
            today,
            warn_until,
            tags,
            all: false,
        }
    }

    #[test]
    fn all_keeps_a_future_date_as_a_pending_tag() {
        let todo_by_tags = todo_by();
        let today = Date::new(2998, 1, 1).unwrap();
        let warn_until = Date::new(2998, 1, 15).unwrap();
        let c = ScanCtx {
            all: true,
            ..ctx(today, Some(warn_until), &todo_by_tags)
        };
        let mut findings = Vec::new();
        scan_text("f", "// todo-by 2999-02 beyond window", &c, &mut findings);
        scan_text("f", "// todo-by 2998-01-10 in window", &c, &mut findings);
        assert_eq!(findings.len(), 2);
        assert!(matches!(
            &findings[0].kind,
            Kind::DatePending { written, deadline }
                if written == "2999-02" && *deadline == Date::new(2999, 2, 28).unwrap()
        ));
        // Inside the warn window it is still a warning, never a tag.
        assert!(matches!(findings[1].kind, Kind::DueSoon { .. }));
    }

    fn deadline_of(f: &Finding) -> Option<Date> {
        match &f.kind {
            Kind::Overdue { deadline, .. } | Kind::DueSoon { deadline, .. } => Some(*deadline),
            _ => panic!("expected an Overdue or DueSoon finding"),
        }
    }

    #[test]
    fn due_soon_within_warn_window_overdue_beyond_and_before() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let warn_until = Date::new(2999, 1, 15).unwrap();
        let c = ctx(today, Some(warn_until), &todo_by_tags);

        // within warn window: DueSoon
        let mut findings = Vec::new();
        scan_text("f", "// todo-by 2999-01-10 in window", &c, &mut findings);
        assert_eq!(findings.len(), 1);
        assert!(matches!(findings[0].kind, Kind::DueSoon { .. }));
        assert_eq!(deadline_of(&findings[0]), Date::new(2999, 1, 10));

        // beyond warn window: no finding
        let mut findings = Vec::new();
        scan_text(
            "f",
            "// todo-by 2999-02-01 beyond window",
            &c,
            &mut findings,
        );
        assert!(findings.is_empty());

        // already overdue: Overdue, not DueSoon
        let mut findings = Vec::new();
        scan_text(
            "f",
            "// todo-by 2998-12-31 already overdue",
            &c,
            &mut findings,
        );
        assert_eq!(findings.len(), 1);
        assert!(matches!(findings[0].kind, Kind::Overdue { .. }));
        assert_eq!(deadline_of(&findings[0]), Date::new(2998, 12, 31));
    }

    #[test]
    fn warn_until_none_disables_due_soon() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let mut findings = Vec::new();
        scan_text("f", "// todo-by 2999-01-10 near future", &c, &mut findings);
        assert!(findings.is_empty());
    }

    #[test]
    fn scan_reader_skips_binary_and_decodes_invalid_utf8_lossily() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let scan = |label: &str, bytes: &[u8]| {
            let mut findings = Vec::new();
            scan_reader(label, &mut &bytes[..], &c, &mut findings).expect("scan bytes");
            findings
        };

        // NUL in the first 8 KiB: treated as binary, no findings.
        assert!(scan("bin", b"\x00// todo-by 2998-01-01 hidden in binary").is_empty());

        // A NUL past the window is content, not a verdict: the window is a
        // fixed 8 KiB, never "anywhere in the bytes". The NUL sits on the
        // first byte outside it, which is only reachable at all because
        // the prefix came back full and a second read went looking.
        let mut content = b"// todo-by 2998-01-01 before a distant NUL\n".to_vec();
        content.resize(BINARY_PREFIX, b'x');
        content.push(0);
        let findings = scan("late-nul", &content);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 1);

        // Invalid UTF-8 elsewhere must not abort the scan of a valid tag.
        let mut content = b"\xff\xfe garbage\n".to_vec();
        content.extend_from_slice(b"// todo-by 2998-01-01 still found\n");
        let findings = scan("mixed", &content);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 2);
    }

    /// A directory for one test's fixture files, named after the test so
    /// concurrent tests never collide and after the process so a leftover
    /// from an earlier run is never mistaken for this one's.
    fn fixture_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("todo-by-scanner-{}-{tag}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create fixture dir");
        dir
    }

    fn scan_fixture(path: &Path, c: &ScanCtx) -> Vec<Finding> {
        let mut findings = Vec::new();
        scan_file(path, c, &mut findings).expect("scan fixture");
        findings
    }

    /// A source that refuses to give up anything past the detection
    /// prefix, so a reader that asks gets an error rather than the bytes.
    struct PrefixOnly<'a> {
        content: &'a [u8],
        pos: usize,
    }

    impl Read for PrefixOnly<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.pos >= BINARY_PREFIX {
                return Err(std::io::Error::other("read past the detection prefix"));
            }
            let n = buf.len().min(self.content.len() - self.pos);
            buf[..n].copy_from_slice(&self.content[self.pos..self.pos + n]);
            self.pos += n;
            Ok(n)
        }
    }

    #[test]
    fn a_binary_source_is_never_read_past_the_prefix() {
        // The claim this change exists to make, and the one findings alone
        // cannot check: reporting nothing is also what reading the whole
        // file and throwing it away did. Here reading on is an error, so
        // restoring that order fails rather than passing quietly.
        let mut content = vec![0u8; 16];
        content.resize(BINARY_PREFIX * 4, b'x');
        let mut source = PrefixOnly {
            content: &content,
            pos: 0,
        };
        assert!(read_if_text(&mut source).expect("classify").is_none());
        assert_eq!(source.pos, BINARY_PREFIX);
    }

    #[test]
    fn scan_file_decides_binary_from_the_prefix_alone() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let dir = fixture_dir("binary");
        let tag = b"// todo-by 2998-01-01 behind the NUL\n";

        // A NUL anywhere the prefix reaches makes the file binary, so the
        // tag behind it is never reported. The last byte the prefix reaches
        // is the one an off-by-one drops, so it gets its own fixture.
        for (name, nul_at) in [("early-nul", 0), ("last-nul", BINARY_PREFIX - 1)] {
            let path = dir.join(name);
            let mut content = vec![b'x'; nul_at];
            content.push(0);
            content.extend_from_slice(tag);
            std::fs::write(&path, &content).expect("write fixture");
            assert!(scan_fixture(&path, &c).is_empty(), "{name}");
        }

        // The first byte the prefix does not reach: text, so the whole file
        // is read and the tag stands. The same verdict the old
        // read-everything-first order gave, since the window and the rule
        // did not move; reading less must not change what counts as binary.
        let late = dir.join("late-nul");
        let mut content = tag.to_vec();
        content.resize(BINARY_PREFIX, b'x');
        content.push(0);
        std::fs::write(&late, &content).expect("write fixture");
        let findings = scan_fixture(&late, &c);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 1);
    }

    #[test]
    fn scan_file_joins_its_two_reads_without_losing_bytes() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let dir = fixture_dir("seam");

        // A tag whose message straddles the boundary between the prefix
        // read and the read of the rest. The seam is the one thing
        // splitting the read introduced, so a tag lying across it is what
        // proves the second read appends rather than restarting or
        // dropping bytes. The character on the seam is multi-byte on
        // purpose: decoding the two reads separately instead of the joined
        // buffer would leave replacement characters behind, and an
        // ASCII-only fixture would not notice.
        let straddle = dir.join("straddle");
        let mut content = "x".repeat(BINARY_PREFIX - 35);
        content.push('\n');
        let seam_char = '\u{2192}';
        content.push_str("// todo-by 2998-01-01 across the ");
        let seam_char_at = content.len();
        content.push(seam_char);
        assert!(
            seam_char_at < BINARY_PREFIX && seam_char_at + seam_char.len_utf8() > BINARY_PREFIX,
            "fixture must place the character across the seam, not beside it"
        );
        content.push_str(" seam\n");
        std::fs::write(&straddle, &content).expect("write fixture");
        let findings = scan_fixture(&straddle, &c);
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].line, 2);
        assert_eq!(findings[0].message, format!("across the {seam_char} seam"));

        // A file exactly the prefix length, where the second read has
        // nothing to add and must not be mistaken for a truncated file.
        let exact = dir.join("exact");
        let mut content = String::from("// todo-by 2998-01-01 exactly the prefix\n");
        content.push_str(&"x".repeat(BINARY_PREFIX - content.len()));
        assert_eq!(content.len(), BINARY_PREFIX);
        std::fs::write(&exact, &content).expect("write fixture");
        assert_eq!(scan_fixture(&exact, &c).len(), 1);

        // An empty file reads as text and reports nothing, rather than
        // erroring on the read that finds no prefix at all.
        let empty = dir.join("empty");
        std::fs::write(&empty, b"").expect("write fixture");
        assert!(scan_fixture(&empty, &c).is_empty());
    }

    #[test]
    fn scan_file_surfaces_an_unopenable_path_as_an_error() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let missing = fixture_dir("missing").join("not-here");
        let mut findings = Vec::new();
        assert!(scan_file(&missing, &c, &mut findings).is_err());
    }

    #[test]
    fn scan_text_reports_one_based_line_numbers_and_label() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let text = "line one\n// todo-by 2998-01-01 overdue here\nline three\n// todo-by 2998-06-06 also overdue";
        let mut findings = Vec::new();
        scan_text("some/file.rs", text, &c, &mut findings);
        assert_eq!(findings.len(), 2);
        assert_eq!(findings[0].file, "some/file.rs");
        assert_eq!(findings[0].line, 2);
        assert_eq!(findings[1].file, "some/file.rs");
        assert_eq!(findings[1].line, 4);
    }

    // Fixtures below build the tag word and the trigger value in separate
    // format! arguments, same convention as the date fixtures above: the
    // repo's own dogfood scan reads this file as plain text too, and a
    // low-threshold constraint written directly next to the tag word would
    // fire for real now that this feature ships (the repo's version is
    // well past 0.1).

    #[test]
    fn version_triggers_match_across_comment_styles() {
        let todo_by_tags = todo_by();
        let ge = ">=v2.0";
        let gt_pre = ">v1.4.0-rc.1";
        let ge_v = ">=v3.0";
        let cases = [
            (
                format!("// @todo-by {ge} drop legacy endpoint after v2 ships"),
                ge,
                "drop legacy endpoint after v2 ships",
            ),
            (
                format!("# todo-by: {gt_pre} - remove polyfill"),
                gt_pre,
                "remove polyfill",
            ),
            (
                format!("<!-- todo-by {ge_v} delete migration shims -->"),
                ge_v,
                "delete migration shims",
            ),
        ];
        for (line, want_written, want_msg) in cases {
            let (written, msg) =
                match_line(&line, &todo_by_tags).unwrap_or_else(|| panic!("no match: {line}"));
            assert_eq!(written, want_written, "written in {line:?}");
            assert_eq!(msg, want_msg, "message in {line:?}");
        }
    }

    #[test]
    fn unsupported_comparators_become_invalid_trigger() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for cmp in ["<", "<=", "=", "=="] {
            let written = format!("{cmp}2.0");
            let line = format!("// todo-by {written} old behavior");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, &written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }
    }

    #[test]
    fn marked_versions_without_a_comparator_imply_ge() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for written in [
            "v0.2",
            "v1.2.3",
            "v2.0",
            "v2026.01",
            "v2026.01-rc.1",
            // The marker is also what makes a one-component constraint
            // writable at all, since `2026` alone is a retired year-only
            // deadline.
            "v2026",
        ] {
            let line = format!("// todo-by {written} drop legacy");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::VersionPending {
                    written: w,
                    constraint,
                } => {
                    assert_eq!(w, written, "{line:?}");
                    assert_eq!(
                        constraint,
                        &Constraint::parse(&format!(">={written}")).unwrap(),
                        "{written:?} must mean >={written}"
                    );
                }
                _ => panic!("expected VersionPending for {line:?}"),
            }
        }
    }

    #[test]
    fn unmarked_numbers_are_reported_never_guessed_at() {
        // The rule that pays for itself: each of these reads as a version
        // AND as something else (a dotted deadline, a day-first date, the
        // start of a sentence), so none of them is guessed at. Reporting
        // beats both wrong answers, because guessing "version" fails
        // silently: an unsatisfied constraint produces no finding at all.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for written in ["2.0", "2026.01", "2026.09.01", "12.5.2026", "3.5"] {
            let line = format!("// todo-by {written} drop legacy");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }
    }

    #[test]
    fn comparators_need_the_marker_too() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for written in [">=2.0", ">2.0", ">= 2.0"] {
            let line = format!("// todo-by {written} drop legacy");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }
    }

    #[test]
    fn year_only_deadlines_are_reported_not_reinterpreted() {
        // 0.2 read a lone year as Dec 31 of that year. It's dropped rather
        // than silently re-read as a one-component version constraint, so
        // upgrading surfaces every such tag instead of quietly changing
        // when it fires.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let year = "2026";
        let line = format!("// todo-by {year} clean this up");
        let mut findings = Vec::new();
        scan_text("f", &line, &c, &mut findings);
        assert_eq!(findings.len(), 1);
        match &findings[0].kind {
            Kind::InvalidDate { written } => assert_eq!(written, "2026"),
            _ => panic!("expected InvalidDate for a year-only tag"),
        }
    }

    #[test]
    fn bare_spans_need_a_separator_or_a_four_digit_year() {
        let todo_by_tags = todo_by();
        // No separator and not four digits: prose, not a trigger.
        assert_eq!(match_line("// todo-by 2 things left", &todo_by_tags), None);
        assert_eq!(match_line("// todo-by 12345 things", &todo_by_tags), None);
        // Five-digit "year": kept out of the date path, as before.
        assert_eq!(match_line("// todo-by 12345-06 nope", &todo_by_tags), None);
        // A dot needs no four-digit run: that's the bare version form.
        let bare = "0.2";
        let line = format!("// todo-by {bare} drop it");
        let (written, _) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(written, bare);
    }

    #[test]
    fn v_prefix_waives_the_separator_rule_but_needs_a_digit() {
        let todo_by_tags = todo_by();
        let bare = "v2";
        let line = format!("// todo-by {bare} drop it");
        let (written, msg) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(written, bare);
        assert_eq!(msg, "drop it");
        // A letter after the `v` is prose, not a version.
        assert_eq!(match_line("// todo-by version 2 soon", &todo_by_tags), None);
        assert_eq!(match_line("// todo-by v soon", &todo_by_tags), None);
    }

    #[test]
    fn uppercase_v_prefix_is_matched_then_rejected() {
        // Only `v2.0` is valid syntax. `V2.0` is still matched as a
        // version position so it's reported, not skipped as prose: a
        // silently ignored tag never comes due.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for written in ["V3.0", ">=V3.0"] {
            let line = format!("// todo-by {written} drop it");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }
    }

    #[test]
    fn a_dot_outside_the_core_does_not_turn_a_date_into_a_version() {
        // Regression: routing on "contains a dot anywhere" sent these to
        // the version parser, which reads `-09.01` as a pre-release and
        // `+note.txt` as build metadata. Both parsed, went unsatisfied,
        // and vanished, turning a mistyped deadline into silence.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for written in [
            "2025-09.01",
            "2025-09-01.Please",
            "2025+note.txt",
            "2025/09/01",
        ] {
            let line = format!("// todo-by {written} cleanup");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidDate { written: w } => assert_eq!(w, written, "{line:?}"),
                _ => panic!("expected InvalidDate for {line:?}"),
            }
        }
    }

    #[test]
    fn a_malformed_tail_cannot_truncate_a_constraint() {
        // `>=2.0/3.0` must not be read as `>=2.0` with `/3.0` demoted to
        // the message: a silently weakened constraint fires too early.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let written = ">=2.0/3.0";
        let line = format!("// todo-by {written} truncated");
        let mut findings = Vec::new();
        scan_text("f", &line, &c, &mut findings);
        assert_eq!(findings.len(), 1);
        match &findings[0].kind {
            Kind::InvalidTrigger { written: w } => assert_eq!(w, written),
            _ => panic!("expected InvalidTrigger, the tail must not be discarded"),
        }
    }

    #[test]
    fn non_ascii_text_ends_a_span_instead_of_corrupting_it() {
        // Unlike `/`, a non-ASCII byte starts the message. Consuming it
        // would break every language that doesn't put a space after the
        // trigger.
        let todo_by_tags = todo_by();
        let (written, msg) = match_line("// todo-by 2999-01-01完了", &todo_by_tags).unwrap();
        assert_eq!(written, "2999-01-01");
        assert_eq!(msg, "完了");
    }

    #[test]
    fn a_dash_keeps_it_a_date_and_a_marker_makes_it_a_version() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);

        let mut findings = Vec::new();
        scan_text("f", "// todo-by 2998-01 dashed date", &c, &mut findings);
        assert!(matches!(findings[0].kind, Kind::Overdue { .. }));

        let mut findings = Vec::new();
        let marked = "v2998.01";
        scan_text("f", &format!("// todo-by {marked}"), &c, &mut findings);
        assert!(matches!(findings[0].kind, Kind::VersionPending { .. }));

        // The same digits without either marking are what the rule exists
        // to catch: reported, so the author picks one.
        let mut findings = Vec::new();
        let unmarked = "2998.01";
        scan_text("f", &format!("// todo-by {unmarked}"), &c, &mut findings);
        assert!(matches!(findings[0].kind, Kind::InvalidTrigger { .. }));
    }

    #[test]
    fn a_space_after_the_comparator_changes_nothing() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);

        for written in [">= v2.0", ">=  v2.0", "> v2.0", ">= v2999"] {
            let line = format!("// todo-by {written} drop it");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::VersionPending {
                    written: w,
                    constraint,
                } => {
                    assert_eq!(w, written, "{line:?}");
                    assert_eq!(
                        constraint,
                        &Constraint::parse(&written.replace(' ', "")).unwrap(),
                        "spacing must not change meaning: {line:?}"
                    );
                }
                _ => panic!("expected VersionPending for {line:?}"),
            }
        }

        // The unmarked spellings are reported, not dropped, and the space
        // makes no difference to that either. This is the pairing the rule
        // turns on: `>=2` and `>= 2` are the same mistake, so a version of
        // the parser that answered one and silently ignored the other would
        // hide the tag from exactly the author who needed telling.
        for written in [">=2", ">= 2", "> 2", ">= 12345"] {
            let line = format!("// todo-by {written} drop it");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }

        // Prose still needs a digit to commit, or the shell redirection in
        // this project's own docs would become a tag.
        for line in ["// todo-by > out.txt", "// todo-by <PATHS>"] {
            assert_eq!(match_line(line, &todo_by_tags), None, "{line:?}");
        }
    }

    #[test]
    fn range_comparators_are_rejected_loudly() {
        // `^1.0` and `~1.0` pin an upper bound this tool can't act on.
        // Leaving them out of COMPARATORS entirely would skip the tag with
        // no output at all, which is the one outcome worth avoiding.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        for cmp in ["^", "~"] {
            let written = format!("{cmp}2.0");
            let line = format!("// todo-by {written} drop it");
            let mut findings = Vec::new();
            scan_text("f", &line, &c, &mut findings);
            assert_eq!(findings.len(), 1, "{line:?}");
            match &findings[0].kind {
                Kind::InvalidTrigger { written: w } => assert_eq!(w, &written, "{line:?}"),
                _ => panic!("expected InvalidTrigger for {line:?}"),
            }
        }
    }

    #[test]
    fn prose_after_tag_does_not_match_as_version() {
        let todo_by_tags = todo_by();
        assert_eq!(match_line("todo-by <PATHS>...", &todo_by_tags), None);
        assert_eq!(match_line("todo-by > out.txt", &todo_by_tags), None);
    }

    #[test]
    fn malformed_version_is_consumed_whole_not_truncated() {
        let todo_by_tags = todo_by();
        let bad = ">=2.x";
        let line = format!("// todo-by {bad} typo");
        let (written, msg) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(written, bad);
        assert_eq!(msg, "typo");
        assert!(
            Constraint::parse(written).is_none(),
            "{bad:?} must be reported invalid, not truncated to a valid-looking prefix"
        );
    }

    #[test]
    fn version_candidates_ignore_the_warn_window() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let warn_until = Date::new(2999, 1, 15).unwrap();
        let written = ">=v2.0";
        let line = format!("// todo-by {written} drop it");

        let mut findings = Vec::new();
        scan_text("f", &line, &ctx(today, None, &todo_by_tags), &mut findings);
        assert_eq!(findings.len(), 1);
        assert!(matches!(findings[0].kind, Kind::VersionPending { .. }));

        let mut findings = Vec::new();
        scan_text(
            "f",
            &line,
            &ctx(today, Some(warn_until), &todo_by_tags),
            &mut findings,
        );
        assert_eq!(findings.len(), 1);
        assert!(matches!(findings[0].kind, Kind::VersionPending { .. }));
    }

    #[test]
    fn a_line_with_a_date_trigger_then_a_version_trigger_reports_both() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let ge = ">=v2.0";
        let line = format!("// todo-by 2998-01-01 overdue, todo-by {ge} drop legacy");
        let mut findings = Vec::new();
        scan_text("f", &line, &c, &mut findings);
        assert_eq!(findings.len(), 2, "{line:?}");
        assert!(matches!(findings[0].kind, Kind::Overdue { .. }));
        assert!(matches!(findings[1].kind, Kind::VersionPending { .. }));
    }

    #[test]
    fn version_trigger_does_not_shadow_a_later_overdue_date_on_the_same_line() {
        // Regression: scanning used to stop after a line's first trigger,
        // silently dropping everything after it. A version candidate
        // "shadowed" a later overdue date this way; both must be reported.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let ge = ">=v999.0"; // "unsatisfied" once main.rs resolves it; the scanner just emits VersionPending
        let line = format!("// todo-by {ge} not yet, todo-by 2998-01-01 also overdue");
        let mut findings = Vec::new();
        scan_text("f", &line, &c, &mut findings);
        assert_eq!(findings.len(), 2, "{line:?}");
        assert!(matches!(findings[0].kind, Kind::VersionPending { .. }));
        assert!(matches!(findings[1].kind, Kind::Overdue { .. }));
        // Acceptable: the earlier trigger's message is the untouched rest
        // of the line, so it includes the later trigger's text verbatim.
        assert_eq!(
            findings[0].message,
            "not yet, todo-by 2998-01-01 also overdue"
        );
    }

    #[test]
    fn underscore_in_version_span_is_consumed_whole_and_reported_invalid() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let bad = ">=2.0_rc.1";
        let line = format!("// todo-by {bad} typo");
        let mut findings = Vec::new();
        scan_text("f", &line, &c, &mut findings);
        assert_eq!(findings.len(), 1, "{line:?}");
        match &findings[0].kind {
            Kind::InvalidTrigger { written } => assert_eq!(written, bad),
            _ => panic!("expected InvalidTrigger for {line:?}"),
        }
    }

    #[test]
    fn html_comment_closer_does_not_corrupt_a_date_span() {
        // Before the backoff, the closer's two hyphens got swallowed into
        // the date span ("2998-09-01--"), which failed to parse and
        // misreported as InvalidDate instead of the real (overdue) date.
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let mut findings = Vec::new();
        scan_text("f", "<!-- todo-by 2998-09-01-->", &c, &mut findings);
        assert_eq!(findings.len(), 1);
        match &findings[0].kind {
            Kind::Overdue { written, deadline } => {
                assert_eq!(written, "2998-09-01");
                assert_eq!(*deadline, Date::new(2998, 9, 1).unwrap());
            }
            _ => panic!("expected Overdue, the closer must not corrupt the date span"),
        }
    }

    #[test]
    fn html_comment_closer_does_not_corrupt_a_version_span() {
        let todo_by_tags = todo_by();
        let today = Date::new(2999, 1, 1).unwrap();
        let c = ctx(today, None, &todo_by_tags);
        let mut findings = Vec::new();
        let ge = ">=v2.0";
        scan_text("f", &format!("<!-- todo-by {ge}-->"), &c, &mut findings);
        assert_eq!(findings.len(), 1);
        match &findings[0].kind {
            Kind::VersionPending { written, .. } => assert_eq!(written, ">=v2.0"),
            _ => panic!("expected VersionPending, the closer must not corrupt the version span"),
        }
    }

    #[test]
    fn trailing_double_hyphen_without_a_close_angle_is_still_consumed() {
        // Genuine content, not a comment closer (no '>' right after): must
        // stay part of the span and be rejected as malformed, not silently
        // trimmed the way a real "-->" closer is. Built at runtime: this
        // is an InvalidDate regardless of "today", so a literal here would
        // flag the repo's own dogfood scan.
        let todo_by_tags = todo_by();
        let bad = "2026-09-01--";
        let line = format!("// todo-by {bad} typo");
        let (date, msg) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(date, bad);
        assert_eq!(msg, "typo");
        assert_eq!(crate::date::deadline(date), None);
    }

    #[test]
    fn trailing_double_hyphen_without_a_close_angle_is_still_consumed_in_version_span() {
        let todo_by_tags = todo_by();
        let bad = ">=2.0--";
        let line = format!("// todo-by {bad} typo");
        let (written, msg) = match_line(&line, &todo_by_tags).unwrap();
        assert_eq!(written, bad);
        assert_eq!(msg, "typo");
    }

    /// The tag text, deliberately never written as a literal that is
    /// followed by a trigger: the tag word written next to a reference
    /// anywhere in this file would be a live tag and would flag the
    /// repository's own dogfood scan, the same reason the date tests
    /// build their input at runtime.
    const TAG: &str = "todo-by";

    fn issue_kind(line: &str) -> Kind {
        let ctx = ScanCtx {
            today: Date::new(2026, 8, 26).unwrap(),
            warn_until: None,
            tags: &todo_by(),
            all: false,
        };
        let mut findings = Vec::new();
        scan_text("f", line, &ctx, &mut findings);
        assert_eq!(findings.len(), 1, "expected one finding for {line:?}");
        findings.pop().expect("one finding").kind
    }

    #[test]
    fn matches_both_issue_spellings_and_trims_surrounding_syntax() {
        let cases = [
            (format!("// {TAG} #123 drop shim"), "#123", "drop shim"),
            (format!("<!-- {TAG} #99 polyfill -->"), "#99", "polyfill"),
            (format!("<!-- {TAG} #99--> tail"), "#99", "tail"),
            (
                format!("// {TAG} https://github.com/o/r/issues/7 - cross repo"),
                "https://github.com/o/r/issues/7",
                "cross repo",
            ),
            (
                format!("// {TAG} https://github.com/o/r/pull/7. sentence"),
                "https://github.com/o/r/pull/7",
                "sentence",
            ),
            (
                format!("/* {TAG} https://github.com/o/r/issues/7*/"),
                "https://github.com/o/r/issues/7",
                "",
            ),
            (
                format!("<!-- {TAG} https://github.com/o/r/issues/7--> tail"),
                "https://github.com/o/r/issues/7",
                "tail",
            ),
        ];
        for (line, written, message) in cases {
            assert_eq!(
                match_line(&line, &todo_by()),
                Some((written, message.to_string())),
                "{line}"
            );
        }
    }

    #[test]
    fn sentence_punctuation_after_a_reference_is_not_part_of_it() {
        for (line, written) in [
            (format!("// {TAG} #123. drop the shim"), "#123"),
            (format!("// {TAG} #123, drop the shim"), "#123"),
            (format!("// {TAG} #123) drop the shim"), "#123"),
        ] {
            let (got, _) = match_line(&line, &todo_by()).expect("matched");
            assert_eq!(got, written, "{line}");
        }
        // An interior dot is still part of the token, so a typo reaches its
        // validator whole instead of resolving to the wrong issue.
        assert_eq!(
            match_line(&format!("// {TAG} #1.2 typo"), &todo_by()),
            Some(("#1.2", "typo".to_string()))
        );
    }

    #[test]
    fn a_permalink_with_a_fragment_is_still_a_trigger() {
        let line = format!("// {TAG} https://github.com/o/r/issues/12#issuecomment-9 drop it");
        let (written, message) = match_line(&line, &todo_by()).expect("matched");
        assert_eq!(written, "https://github.com/o/r/issues/12#issuecomment-9");
        assert_eq!(message, "drop it");
        assert!(matches!(issue_kind(&line), Kind::IssuePending { .. }));
    }

    #[test]
    fn punctuation_flush_against_a_comment_closer_still_resolves() {
        // The closer has to come off before the sentence punctuation does,
        // or the `--` stays in the span: the hash form then reports a good
        // reference as unusable, and the URL form disappears entirely.
        for (line, written) in [
            (format!("<!-- {TAG} #123.--> tail"), "#123"),
            (
                format!("<!-- {TAG} https://github.com/o/r/issues/7.--> tail"),
                "https://github.com/o/r/issues/7",
            ),
        ] {
            let (got, message) = match_line(&line, &todo_by()).expect("matched");
            assert_eq!(got, written, "{line}");
            assert_eq!(message, "tail", "{line}");
        }
    }

    #[test]
    fn github_own_spellings_are_reported_not_ignored() {
        // GitHub renders all three as issue links, so people type them.
        // Each earns an error naming the spelling this tool takes, the same
        // way a malformed date or an unmarked version does.
        for (trigger, expected) in [
            (
                "staabm/phpstan-dba#452",
                "https://github.com/staabm/phpstan-dba/issues/452",
            ),
            ("repo#7", "\"#7\""),
            ("GH-123", "\"#123\""),
        ] {
            let line = format!("// {TAG} {trigger} drop the shim");
            let (written, message) = match_line(&line, &todo_by()).expect("matched");
            assert_eq!(written, trigger, "{line}");
            assert_eq!(message, "drop the shim", "{line}");
            match issue_kind(&line) {
                Kind::IssueError { detail, .. } => {
                    assert!(detail.contains(expected), "{trigger}: {detail}")
                }
                _ => panic!("expected an error finding for {trigger}"),
            }
        }
    }

    #[test]
    fn a_token_without_the_marker_is_still_prose() {
        // The marker requirement is load-bearing: tags are configurable, so
        // a project matching on `todo` must not have every plain TODO
        // reported just because the token after it is unrecognized.
        for trigger in [
            "refactor",
            "later",
            "docs/readme.md#section",
            "fix#abc",
            "GH-x",
        ] {
            let line = format!("// {TAG} {trigger} some prose");
            assert_eq!(match_line(&line, &todo_by()), None, "{line}");
        }
    }

    #[test]
    fn a_lone_hash_is_prose_not_a_trigger() {
        for line in [
            format!("// {TAG} # not a reference"),
            format!("// {TAG} #"),
            format!("// {TAG} http"),
        ] {
            assert_eq!(match_line(&line, &todo_by()), None, "{line}");
        }
    }

    #[test]
    fn a_url_that_is_not_an_issue_link_stays_prose() {
        // A URL is not a marker the way `#` is, so prose that mentions the
        // tag next to a link (the repository's own Homebrew formula does)
        // must not turn into a finding.
        for line in [
            format!("#   brew tap alies-dev/{TAG} https://github.com/alies-dev/{TAG}"),
            format!("// {TAG} https://github.com/o/r"),
            format!("// {TAG} https://example.com/"),
            format!("// {TAG} https://github.com/o/r/commits/1"),
            format!("// {TAG} https://git.acme.corp/scm/team/app/blob/main/pulls/5"),
            format!("// {TAG} https://github.com/acme/app/blob/main/-/issues/5/README.md"),
        ] {
            assert_eq!(match_line(&line, &todo_by()), None, "{line}");
        }
    }

    #[test]
    fn a_foreign_tracker_url_is_reported_not_resolved() {
        // These shapes say which tracker they belong to, so unlike an
        // arbitrary link they are a trigger nobody can check: reported,
        // never pending, so they never reach the network.
        for url in [
            "https://gitlab.com/grp/proj/-/issues/5",
            "https://gitlab.com/grp/proj/-/merge_requests/5",
            "https://gitlab.com/grp/proj/-/work_items/5",
            "https://acme.atlassian.net/browse/PROJ-12",
            "https://codeberg.org/o/r/pulls/5",
            "https://bitbucket.org/o/r/pull-requests/5",
            "https://gitlab.com/grp/proj/-/merge_requests/5/diffs",
            "https://gitlab.com/o/r/issues/5",
            "https://codeberg.org:8443/o/r/issues/5",
            "https://bitbucket.org/o/r/pull-requests/5/diff",
            "HTTPS://gitlab.com/o/r/issues/5",
            "https://gitlab.com/grp/proj/-/issues/10000000",
        ] {
            let line = format!("// {TAG} {url}. drop the shim");
            let (written, message) = match_line(&line, &todo_by()).expect("matched");
            assert_eq!(written, url);
            assert_eq!(message, "drop the shim");
            match issue_kind(&line) {
                Kind::IssueError { detail, .. } => {
                    assert!(detail.contains("not supported"), "{url}: {detail}")
                }
                _ => panic!("expected an error finding for {url}"),
            }
        }
    }

    #[test]
    fn valid_references_become_pending_candidates() {
        assert!(matches!(
            issue_kind(&format!("// {TAG} #123 msg")),
            Kind::IssuePending { ref written, .. } if written == "#123"
        ));
        for url in [
            "https://github.com/o/r/issues/7",
            "HTTPS://github.com/o/r/issues/7",
        ] {
            assert!(
                matches!(
                    issue_kind(&format!("// {TAG} {url} msg")),
                    Kind::IssuePending { .. }
                ),
                "{url}"
            );
        }
    }

    #[test]
    fn unusable_hash_references_report_rather_than_vanish() {
        for line in [
            format!("// {TAG} #0 msg"),
            format!("// {TAG} #12x msg"),
            format!("// {TAG} #1.2 msg"),
        ] {
            assert!(
                matches!(issue_kind(&line), Kind::IssueError { .. }),
                "expected an error finding for {line:?}"
            );
        }
    }

    #[test]
    fn an_issue_and_a_date_on_one_line_are_two_findings() {
        let ctx = ScanCtx {
            today: Date::new(2026, 8, 26).unwrap(),
            warn_until: None,
            tags: &todo_by(),
            all: false,
        };
        let mut findings = Vec::new();
        let line = format!("// {TAG} #5 and {TAG} 2020-01-01 both");
        scan_text("f", &line, &ctx, &mut findings);
        assert_eq!(findings.len(), 2);
        assert!(matches!(findings[0].kind, Kind::IssuePending { .. }));
        assert!(matches!(findings[1].kind, Kind::Overdue { .. }));
    }
}
