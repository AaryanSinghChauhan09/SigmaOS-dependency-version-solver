#![forbid(unsafe_code)]
// SPDX-License-Identifier: GPL-3.0-or-later
//! SigmaOS-dependency-version-solver: Debian version comparison and
//! dependency constraint resolution.
//!
//! Inspired by `deb-version(7)` and dpkg's version comparison: parses
//! `[epoch:]upstream[-revision]` versions, compares them with correct
//! tilde/letter/digit semantics, evaluates `(>= x)`, `(<< y)`,
//! `(= z)` constraints, and resolves `a | b` alternatives.

use std::cmp::Ordering;

/// A parsed Debian version: `epoch:upstream-revision`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DebianVersion {
    /// Epoch (default 0).
    pub epoch: u64,
    /// Upstream part.
    pub upstream: String,
    /// Debian revision (empty when absent).
    pub revision: String,
}

impl DebianVersion {
    /// Parse a Debian version string. Rejects empty/non-ASCII.
    pub fn parse(s: &str) -> Result<Self, String> {
        if s.is_empty()
            || !s.is_ascii()
            || s.chars().any(|c| c.is_whitespace() || c.is_ascii_control())
        {
            return Err(format!("invalid version {s:?}"));
        }
        // epoch: everything before last ':' ... actually first ':' splits
        // epoch only if the prefix is all digits.
        let (epoch, rest) = match s.split_once(':') {
            Some((e, r)) if !e.is_empty() && e.chars().all(|c| c.is_ascii_digit()) => (
                e.parse::<u64>()
                    .map_err(|_| format!("bad epoch in {s:?}"))?,
                r,
            ),
            _ => (0, s),
        };
        // revision: split on LAST '-' (upstream may contain '-').
        let (upstream, revision) = match rest.rsplit_once('-') {
            Some((u, r)) => (u.to_string(), r.to_string()),
            None => (rest.to_string(), String::new()),
        };
        if upstream.is_empty() {
            return Err(format!("empty upstream in {s:?}"));
        }
        Ok(Self {
            epoch,
            upstream,
            revision,
        })
    }
}

impl Ord for DebianVersion {
    fn cmp(&self, other: &Self) -> Ordering {
        self.epoch
            .cmp(&other.epoch)
            .then_with(|| verrevcmp(&self.upstream, &other.upstream))
            .then_with(|| verrevcmp(&self.revision, &other.revision))
    }
}

impl PartialOrd for DebianVersion {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// dpkg `order()`: digits defer to numeric comparison (order 0), letters
/// sort by ASCII value, `~` sorts before everything (-1), other
/// punctuation sorts after letters (+256), end-of-string is 0.
fn order(c: u8) -> i32 {
    if c.is_ascii_digit() {
        0
    } else if c.is_ascii_alphabetic() {
        c as i32
    } else if c == b'~' {
        -1
    } else if c != 0 {
        c as i32 + 256
    } else {
        0
    }
}

/// Debian `verrevcmp` algorithm: compare two version component strings.
/// Tilde sorts before everything (including end-of-string); digits
/// compare numerically with leading zeros ignored; letters compare by
/// ASCII; digit runs of different length sort higher; punctuation sorts
/// after letters.
pub fn verrevcmp(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let (mut i, mut j) = (0usize, 0usize);
    loop {
        // Compare the non-digit prefix of each side.
        while (i < a.len() && !a[i].is_ascii_digit()) || (j < b.len() && !b[j].is_ascii_digit()) {
            let ac = order(if i < a.len() { a[i] } else { 0 });
            let bc = order(if j < b.len() { b[j] } else { 0 });
            if ac != bc {
                return if ac < bc {
                    Ordering::Less
                } else {
                    Ordering::Greater
                };
            }
            if i < a.len() {
                i += 1;
            }
            if j < b.len() {
                j += 1;
            }
        }
        // Skip leading zeros, then compare digit runs numerically.
        while i < a.len() && a[i] == b'0' {
            i += 1;
        }
        while j < b.len() && b[j] == b'0' {
            j += 1;
        }
        let mut first_diff = 0i32;
        while i < a.len() && j < b.len() && a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            if first_diff == 0 {
                first_diff = a[i] as i32 - b[j] as i32;
            }
            i += 1;
            j += 1;
        }
        if i < a.len() && a[i].is_ascii_digit() {
            return Ordering::Greater;
        }
        if j < b.len() && b[j].is_ascii_digit() {
            return Ordering::Less;
        }
        if first_diff != 0 {
            return if first_diff < 0 {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        if i >= a.len() && j >= b.len() {
            return Ordering::Equal;
        }
    }
}

/// A single version constraint: operator + version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Constraint {
    /// `>= v`
    Gte(DebianVersion),
    /// `> v`
    Gt(DebianVersion),
    /// `<= v`
    Lte(DebianVersion),
    /// `< v`
    Lt(DebianVersion),
    /// `= v` (exact)
    Eq(DebianVersion),
    /// `!= v`
    Ne(DebianVersion),
}

impl Constraint {
    /// Parse `(>= 1.2)` style bodies — the caller strips parens.
    pub fn parse(body: &str) -> Result<Self, String> {
        let body = body.trim();
        for (op, mk) in [
            (">=", Constraint::Gte as fn(DebianVersion) -> Constraint),
            ("<=", Constraint::Lte),
            ("!=", Constraint::Ne),
            (">>", Constraint::Gt),
            ("<<", Constraint::Lt),
            (">", Constraint::Gt),
            ("<", Constraint::Lt),
            ("=", Constraint::Eq),
        ] {
            if let Some(rest) = body.strip_prefix(op) {
                let v = DebianVersion::parse(rest.trim())?;
                return Ok(mk(v));
            }
        }
        Err(format!("cannot parse constraint {body:?}"))
    }

    /// Does `ver` satisfy this constraint?
    pub fn satisfied_by(&self, ver: &DebianVersion) -> bool {
        match self {
            Self::Gte(v) => ver >= v,
            Self::Gt(v) => ver > v,
            Self::Lte(v) => ver <= v,
            Self::Lt(v) => ver < v,
            Self::Eq(v) => ver == v,
            Self::Ne(v) => ver != v,
        }
    }

    pub fn describe(&self) -> String {
        match self {
            Self::Gte(v) => format!(">= {}", v.raw()),
            Self::Gt(v) => format!("> {}", v.raw()),
            Self::Lte(v) => format!("<= {}", v.raw()),
            Self::Lt(v) => format!("< {}", v.raw()),
            Self::Eq(v) => format!("= {}", v.raw()),
            Self::Ne(v) => format!("!= {}", v.raw()),
        }
    }
}

impl DebianVersion {
    /// Reconstruct the canonical string (epoch only when nonzero).
    pub fn raw(&self) -> String {
        let base = if self.revision.is_empty() {
            self.upstream.clone()
        } else {
            format!("{}-{}", self.upstream, self.revision)
        };
        if self.epoch == 0 {
            base
        } else {
            format!("{}:{}", self.epoch, base)
        }
    }
}

/// A dependency spec: `name`, optional arch `:any`, version constraint,
/// or `|` alternative list handled by the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DepSpec {
    /// Package name.
    pub name: String,
    /// Optional architecture qualifier (`:any`, `:amd64`).
    pub arch: Option<String>,
    /// Version constraint if present.
    pub constraint: Option<Constraint>,
}

/// Parse a single dependency term: `libc6 (>= 2.34)`, `foo:any`,
/// `mail-transport-agent`.
pub fn parse_dep_term(term: &str) -> Result<DepSpec, String> {
    let term = term.trim();
    if term.is_empty() {
        return Err("empty dependency term".into());
    }
    // Split off parenthesized constraint first.
    let (head, constraint) = match term.split_once('(') {
        Some((h, rest)) => {
            let body = rest.trim_end_matches(')').trim();
            (h.trim(), Some(Constraint::parse(body)?))
        }
        None => (term, None),
    };
    // arch qualifier: last ':' segment if it looks like an arch
    let (name, arch) = match head.rsplit_once(':') {
        Some((n, a))
            if !a.is_empty()
                && a.chars().all(|c| c.is_ascii_alphanumeric())
                && n.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.' | '_')) =>
        {
            (n.to_string(), Some(a.to_string()))
        }
        _ => (head.to_string(), None),
    };
    if name.is_empty() {
        return Err(format!("empty package name in {term:?}"));
    }
    Ok(DepSpec {
        name,
        arch,
        constraint,
    })
}

/// Parse a full dependency expression with `|` alternatives.
pub fn parse_dep_expr(expr: &str) -> Result<Vec<Vec<DepSpec>>, String> {
    // Groups separated by ',' are ANDed; '|' inside splits alternatives.
    let mut groups = Vec::new();
    for group in expr.split(',') {
        let mut alts = Vec::new();
        for term in group.split('|') {
            alts.push(parse_dep_term(term)?);
        }
        if !alts.is_empty() {
            groups.push(alts);
        }
    }
    if groups.is_empty() {
        return Err("empty dependency expression".into());
    }
    Ok(groups)
}

/// Evaluate a parsed dependency expression against an installed-version
/// lookup `name -> DebianVersion`. Each `|` group needs at least one
/// satisfied alternative; every `,` group must be satisfied.
pub fn satisfies_expr<F>(expr: &str, lookup: &F) -> Result<bool, String>
where
    F: Fn(&str) -> Option<DebianVersion>,
{
    let groups = parse_dep_expr(expr)?;
    for alts in groups {
        let ok = alts.iter().any(|spec| {
            lookup(&spec.name)
                .is_some_and(|v| spec.constraint.as_ref().is_none_or(|c| c.satisfied_by(&v)))
        });
        if !ok {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Resolve the best version from `candidates` satisfying `spec`'s
/// constraint. Returns the maximum Debian version, or `None`.
pub fn resolve_best(
    spec: &DepSpec,
    candidates: &[String],
) -> Result<Option<DebianVersion>, String> {
    let mut best: Option<DebianVersion> = None;
    for c in candidates {
        let v = DebianVersion::parse(c)?;
        let ok = spec
            .constraint
            .as_ref()
            .is_none_or(|con| con.satisfied_by(&v));
        if ok && best.as_ref().is_none_or(|b| v > *b) {
            best = Some(v);
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_parse() {
        let v = DebianVersion::parse("1:2.3-4ubuntu1").unwrap();
        assert_eq!(v.epoch, 1);
        assert_eq!(v.upstream, "2.3");
        assert_eq!(v.revision, "4ubuntu1");
        assert_eq!(v.raw(), "1:2.3-4ubuntu1");
        let v2 = DebianVersion::parse("1.0").unwrap();
        assert_eq!(v2.epoch, 0);
        assert!(DebianVersion::parse("").is_err());
    }

    #[test]
    fn version_compare() {
        // Tilde sorts before everything.
        assert!(DebianVersion::parse("1.0~beta1").unwrap() < DebianVersion::parse("1.0").unwrap());
        // Numeric runs compare numerically, not lexically.
        assert!(DebianVersion::parse("1.10").unwrap() > DebianVersion::parse("1.9").unwrap());
        // Letters sort after digits at same position.
        assert!(DebianVersion::parse("1.0a").unwrap() > DebianVersion::parse("1.0").unwrap());
        // Epoch dominates.
        assert!(DebianVersion::parse("1:0.1").unwrap() > DebianVersion::parse("99.9").unwrap());
        // Revision compared after upstream.
        assert!(DebianVersion::parse("1.0-2").unwrap() > DebianVersion::parse("1.0-1").unwrap());
        // Equal round-trip.
        assert_eq!(
            DebianVersion::parse("2:1.2.3-4").unwrap(),
            DebianVersion::parse("2:1.2.3-4").unwrap()
        );
    }

    #[test]
    fn constraint_parse_and_eval() {
        let v = DebianVersion::parse("1.2.3-1").unwrap();
        assert!(Constraint::parse(">= 1.0").unwrap().satisfied_by(&v));
        assert!(!Constraint::parse("> 1.2.3-1").unwrap().satisfied_by(&v));
        assert!(Constraint::parse("<= 1.2.3-1").unwrap().satisfied_by(&v));
        assert!(Constraint::parse("= 1.2.3-1").unwrap().satisfied_by(&v));
        assert!(Constraint::parse("!= 9.9").unwrap().satisfied_by(&v));
        assert!(Constraint::parse("<< 2.0").unwrap().satisfied_by(&v));
        assert!(!Constraint::parse(">> 2.0").unwrap().satisfied_by(&v));
    }

    #[test]
    fn dep_term_parse() {
        let d = parse_dep_term("libc6 (>= 2.34)").unwrap();
        assert_eq!(d.name, "libc6");
        assert!(d.constraint.is_some());
        let d2 = parse_dep_term("awk:any").unwrap();
        assert_eq!(d2.arch.as_deref(), Some("any"));
        let d3 = parse_dep_term("mail-transport-agent").unwrap();
        assert!(d3.constraint.is_none());
    }

    #[test]
    fn expr_satisfies() {
        let pkgs = |n: &str| -> Option<DebianVersion> {
            match n {
                "libc6" => DebianVersion::parse("2.39-0ubuntu8").ok(),
                "mawk" | "gawk" => DebianVersion::parse("1.3.4").ok(),
                _ => None,
            }
        };
        assert!(satisfies_expr("libc6 (>= 2.34), mawk | gawk", &pkgs).unwrap());
        assert!(!satisfies_expr("libc6 (>= 3.0)", &pkgs).unwrap());
        assert!(!satisfies_expr("nonexistent-pkg", &pkgs).unwrap());
    }

    #[test]
    fn resolve_picks_max() {
        let spec = parse_dep_term("foo (>= 1.0)").unwrap();
        let cands = vec!["0.9".into(), "1.0".into(), "1.5".into(), "2.0~rc1".into()];
        let best = resolve_best(&spec, &cands).unwrap().unwrap();
        // 2.0~rc1 beats 1.5 (tilde only loses to the final release 2.0).
        assert_eq!(best.raw(), "2.0~rc1");
    }
}
