//! Repeatable V1 copy audit (#47).
//!
//! Every user-visible string in the shipped crates must stay non-medical and
//! non-judgemental: no diagnostic terms, no absolute "standard / wrong / below
//! target" verdicts, no pass line or score, and no comparison between different
//! exercises. The per-module tests already pin the copy they own; this test is
//! the single scanning entry point that covers every module, including modules
//! added after those tests were written.
//!
//! It parses Rust source with `syn` (so comments and formatting cannot hide a
//! string), skips `#[cfg(test)]` items and `tests/` directories, and checks
//! every string literal in the remaining production code.
//!
//! Run with:
//!
//! ```text
//! cargo test -p raiden-app --test copy_audit -- --nocapture
//! ```

use std::fs;
use std::path::{Path, PathBuf};

use syn::visit::Visit;
use syn::{Attribute, ImplItemFn, ItemConst, ItemFn, ItemMod, LitStr};

const BANNED: [&str; 13] = [
    "诊断",
    "治疗",
    "处方",
    "医疗",
    "标准",
    "错误",
    "不达标",
    "及格",
    "打分",
    "评分",
    "得分",
    "比其他动作",
    "别的动作",
];

#[test]
fn every_user_visible_string_is_non_medical_and_non_judgemental() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for crate_dir in fs::read_dir(root.join("crates")).expect("workspace crates") {
        let crate_dir = crate_dir.expect("crate entry").path();
        if !crate_dir.is_dir() {
            continue;
        }
        let src = crate_dir.join("src");
        if src.is_dir() {
            collect_rust_files(&src, &mut files);
        }
    }
    files.sort();

    let mut audited_strings = 0usize;
    let mut findings = Vec::new();
    for file in &files {
        let source = fs::read_to_string(file)
            .unwrap_or_else(|error| panic!("cannot read {}: {error}", file.display()));
        let parsed = syn::parse_file(&source)
            .unwrap_or_else(|error| panic!("cannot parse {}: {error}", file.display()));
        let mut visitor = CopyVisitor {
            file: file.clone(),
            audited_strings: &mut audited_strings,
            findings: &mut findings,
        };
        visitor.visit_file(&parsed);
    }

    println!(
        "copy audit: {} files, {audited_strings} production string literals, {} finding(s)",
        files.len(),
        findings.len()
    );
    assert!(
        findings.is_empty(),
        "user-visible copy contains forbidden wording:\n{}",
        findings.join("\n")
    );
}

struct CopyVisitor<'a> {
    file: PathBuf,
    audited_strings: &'a mut usize,
    findings: &'a mut Vec<String>,
}

impl<'ast> Visit<'ast> for CopyVisitor<'_> {
    fn visit_item_mod(&mut self, node: &'ast ItemMod) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_mod(self, node);
    }

    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_fn(self, node);
    }

    fn visit_impl_item_fn(&mut self, node: &'ast ImplItemFn) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_impl_item_fn(self, node);
    }

    fn visit_item_const(&mut self, node: &'ast ItemConst) {
        if has_cfg_test(&node.attrs) {
            return;
        }
        syn::visit::visit_item_const(self, node);
    }

    /// Attributes are compiler metadata and doc comments, not UI copy.
    fn visit_attribute(&mut self, _node: &'ast Attribute) {}

    fn visit_lit_str(&mut self, node: &'ast LitStr) {
        let text = node.value();
        *self.audited_strings += 1;
        let Some(term) = BANNED.iter().find(|term| text.contains(**term)) else {
            return;
        };
        if is_allowed(&self.file, &text) {
            return;
        }
        self.findings
            .push(format!("{}: {term:?} in {text:?}", self.file.display()));
    }
}

/// The only two exceptions, each tied to a product spec rather than a user
/// judgement:
///
/// - the #37 speaking-rate tier is deliberately named `慢 / 标准 / 略快`;
///   `标准` describes playback speed, not the user's movement;
/// - the mandatory safety disclaimer says the app does **not** provide
///   `医疗`/`诊断`/`治疗`, so the negated sentence must contain those words.
fn is_allowed(file: &Path, text: &str) -> bool {
    if text.contains("不构成医疗建议") {
        return true;
    }
    if text == "标准" && file.ends_with("raiden-voice/src/settings.rs") {
        return true;
    }
    false
}

fn has_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attribute| {
        attribute.path().is_ident("cfg")
            && attribute
                .meta
                .require_list()
                .map(|list| list.tokens.to_string().contains("test"))
                .unwrap_or(false)
    })
}

fn collect_rust_files(directory: &Path, files: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", directory.display()));
    for entry in entries {
        let path = entry.expect("directory entry").path();
        if path.is_dir() {
            collect_rust_files(&path, files);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            files.push(path);
        }
    }
}
