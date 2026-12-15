#![forbid(unsafe_code)]
//! SigmaOS-dependency-version-solver — Debian version/constraint CLI.
//!
//! Commands:
//!   cmp <v1> <v2>          — compare two Debian versions (-1/0/1)
//!   satisfies <ver> <expr> — check version against dep expression
//!   parse <expr>           — show parsed dependency groups
//!   resolve <pkg> <expr> <v1,v2,...> — pick best candidate
//!   expr-satisfies <expr>  — interactive lookup not supported; use lib

use std::process::ExitCode;

use dependency_version_solver::{parse_dep_expr, resolve_best, satisfies_expr, DebianVersion};

fn fail(msg: impl std::fmt::Display) -> ExitCode {
    eprintln!("sigmaos-dependency-version-solver: {msg}");
    ExitCode::FAILURE
}

const USAGE: &str = "usage: sigmaos-dependency-version-solver <command>\n\
         \n\
         commands:\n\
         \x20 cmp <v1> <v2>\n\
         \x20 satisfies <ver> <dep-expr>\n\
         \x20 parse <dep-expr>\n\
         \x20 resolve <dep-term> <v1,v2,...>";

fn usage() -> ! {
    eprintln!("{USAGE}");
    std::process::exit(2);
}

fn help() -> ! {
    println!("{USAGE}");
    std::process::exit(0);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        help();
    }
    let Some((cmd, rest)) = args.split_first() else {
        usage();
    };
    match cmd.as_str() {
        "cmp" => {
            let (Some(a), Some(b)) = (rest.first(), rest.get(1)) else {
                return fail("usage: cmp <v1> <v2>");
            };
            match (DebianVersion::parse(a), DebianVersion::parse(b)) {
                (Ok(va), Ok(vb)) => {
                    use std::cmp::Ordering::*;
                    println!(
                        "{}",
                        match va.cmp(&vb) {
                            Less => -1,
                            Equal => 0,
                            Greater => 1,
                        }
                    );
                    ExitCode::SUCCESS
                }
                (Err(e), _) | (_, Err(e)) => fail(e),
            }
        }
        "satisfies" => {
            let (Some(ver), Some(expr)) = (rest.first(), rest.get(1)) else {
                return fail("usage: satisfies <ver> <dep-expr>");
            };
            // Single-package lookup: expr must reference `pkg` name from
            // a `pkg=ver` style second arg is complex; instead treat expr
            // terms against a synthetic lookup of the version itself when
            // expr is a bare constraint like ">= 1.0".
            match DebianVersion::parse(ver) {
                Ok(v) => {
                    // If expr parses as a constraint, evaluate directly.
                    if let Ok(c) = dependency_version_solver::Constraint::parse(expr) {
                        println!("{}", c.satisfied_by(&v));
                        return ExitCode::SUCCESS;
                    }
                    // Otherwise build lookup: package name -> this version.
                    // Extract first package name from expr.
                    let name = expr
                        .split(|c: char| c.is_whitespace() || c == '(' || c == '|' || c == ',')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    let lookup = |n: &str| if n == name { Some(v.clone()) } else { None };
                    match satisfies_expr(expr, &lookup) {
                        Ok(ok) => {
                            println!("{ok}");
                            ExitCode::SUCCESS
                        }
                        Err(e) => fail(e),
                    }
                }
                Err(e) => fail(e),
            }
        }
        "parse" => {
            let Some(expr) = rest.first() else {
                return fail("usage: parse <dep-expr>");
            };
            match parse_dep_expr(expr) {
                Ok(groups) => {
                    for (i, alts) in groups.iter().enumerate() {
                        let terms: Vec<String> = alts
                            .iter()
                            .map(|s| {
                                let c = s
                                    .constraint
                                    .as_ref()
                                    .map(|c| format!(" ({})", c.describe()))
                                    .unwrap_or_default();
                                let a =
                                    s.arch.as_ref().map(|a| format!(":{a}")).unwrap_or_default();
                                format!("{}{}{}", s.name, a, c)
                            })
                            .collect();
                        println!("group {}: {}", i + 1, terms.join(" | "));
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => fail(e),
            }
        }
        "resolve" => {
            let (Some(term), Some(list)) = (rest.first(), rest.get(1)) else {
                return fail("usage: resolve <dep-term> <v1,v2,...>");
            };
            let spec = match dependency_version_solver::parse_dep_term(term) {
                Ok(s) => s,
                Err(e) => return fail(e),
            };
            let cands: Vec<String> = list.split(',').map(|s| s.trim().to_string()).collect();
            match resolve_best(&spec, &cands) {
                Ok(Some(v)) => {
                    println!("{}", v.raw());
                    ExitCode::SUCCESS
                }
                Ok(None) => {
                    println!("no candidate satisfies {}", term);
                    ExitCode::FAILURE
                }
                Err(e) => fail(e),
            }
        }
        _ => usage(),
    }
}
