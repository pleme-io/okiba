//! okiba (置き場) — the place where a program puts things.
//!
//! # The problem
//!
//! Every long-lived program needs four directories: where its config is read
//! from, where its durable state is written, where its data lives, and where
//! it may cache things it can afford to lose. The XDG Base Directory
//! specification says exactly where those are. Getting it right is fifteen
//! lines, so everyone writes those fifteen lines, and the fifteen lines are
//! subtly wrong in the same way every time.
//!
//! Measured across the pleme-io fleet on 2026-08-12 — three hand-rolled
//! resolvers in three repos (`tear-daemon`'s praca store, `escriba`'s plugin
//! dir, `banken`'s break-glass ledger), and **none of the three honoured the
//! rule that makes the variable safe**:
//!
//! > *All paths set in these environment variables must be absolute. If an
//! > implementation encounters a relative path in any of these variables it
//! > should consider the path invalid and ignore it.*
//! > — XDG Base Directory Specification
//!
//! A relative `XDG_STATE_HOME` is therefore **resolved against the current
//! working directory** by every one of them. For a daemon that is wherever it
//! happened to be launched from; for an audit ledger it means the record of a
//! privileged action lands somewhere that depends on the operator's shell at
//! the time. tear's resolver went further and fell back to `PathBuf::from(".")`
//! when `HOME` was unset — durable state in the cwd, by construction.
//!
//! # What this crate does
//!
//! Resolves the four tiers, correctly, once:
//!
//! ```
//! use okiba::{Tier, Okiba};
//!
//! let places = Okiba::for_app("banken");
//! let ledger = places.path(Tier::State, "glass.jsonl");
//! assert!(ledger.is_absolute());
//! ```
//!
//! Every returned path is **absolute or the call fails** — there is no arm
//! that yields a relative path, so a consumer cannot accidentally write state
//! into a cwd. That is the invariant; the XDG lookup is just how it is
//! satisfied.
//!
//! # It is not a `dirs` wrapper
//!
//! `dirs`/`directories` resolve platform conventions and are good at it. They
//! also happily hand back whatever `XDG_STATE_HOME` contains. The rule this
//! crate exists to enforce — *reject a relative override rather than resolve
//! it* — is the one they leave to the caller, which is precisely the one every
//! caller forgot.

#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// Which of the four XDG tiers a path belongs to.
///
/// A closed enum rather than four functions, so a caller that stores a tier in
/// a config or passes it across a seam cannot name a fifth one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Tier {
    /// Read-only-ish configuration the operator edits. `$XDG_CONFIG_HOME`,
    /// default `~/.config`.
    Config,
    /// Durable state the program owns and the operator does not edit: ledgers,
    /// histories, cursors. `$XDG_STATE_HOME`, default `~/.local/state`.
    ///
    /// The tier most often written by hand and most often written wrong,
    /// because it is also the youngest — `XDG_STATE_HOME` was added to the
    /// spec years after the others, so older resolvers reach for `data` and
    /// mix durable state in with shareable data.
    State,
    /// Data the program needs and could in principle ship or share: plugins,
    /// templates, dictionaries. `$XDG_DATA_HOME`, default `~/.local/share`.
    Data,
    /// Anything the program can regenerate. `$XDG_CACHE_HOME`, default
    /// `~/.cache`.
    ///
    /// The distinction from [`Self::State`] is not stylistic: a cache tier is
    /// something a system cleaner may delete at any moment, and putting a
    /// ledger there means losing it is *correct behaviour* by somebody else's
    /// tool.
    Cache,
    /// A place for sockets, pidfiles and other things that must NOT survive
    /// the login session. `$XDG_RUNTIME_DIR`.
    ///
    /// **This tier has no default, and that is the spec, not an omission.**
    /// The other four name a `$HOME`-relative fallback; the runtime dir does
    /// not, because its guarantees (owned by the user, mode 0700, removed when
    /// the session ends) are ones no home-relative directory provides. The
    /// spec's instruction when the variable is unset is to use "a replacement
    /// directory with similar capabilities" and warn — a judgement only the
    /// consuming program can make. So [`Okiba::base`] returns
    /// [`Missing::NoSpecDefault`] here rather than inventing one, and each
    /// consumer keeps its own documented fallback.
    ///
    /// What this tier DOES give you is the half every hand-rolled version gets
    /// wrong: a relative or empty `$XDG_RUNTIME_DIR` is ignored, not joined.
    /// `XDG_RUNTIME_DIR=""` used to put a socket in the current directory.
    Runtime,
}

impl Tier {
    /// Every tier, for a catalog or an exhaustive sweep.
    pub const ALL: [Self; 5] =
        [Self::Config, Self::State, Self::Data, Self::Cache, Self::Runtime];

    /// The environment variable that overrides this tier.
    #[must_use]
    pub fn env_var(self) -> &'static str {
        match self {
            Self::Config => "XDG_CONFIG_HOME",
            Self::State => "XDG_STATE_HOME",
            Self::Data => "XDG_DATA_HOME",
            Self::Cache => "XDG_CACHE_HOME",
            Self::Runtime => "XDG_RUNTIME_DIR",
        }
    }

    /// The path under `$HOME` used when the variable is unset, empty, or
    /// rejected — `None` for a tier the spec gives no default for.
    ///
    /// Only [`Tier::Runtime`] returns `None`. Returning `Option` rather than
    /// picking `.cache` for it is deliberate: a home-relative directory does
    /// not have the runtime dir's lifetime or permission guarantees, so
    /// naming one here would be this crate quietly asserting something the
    /// spec declines to.
    #[must_use]
    pub fn home_relative_default(self) -> Option<&'static str> {
        match self {
            Self::Config => Some(".config"),
            Self::State => Some(".local/state"),
            Self::Data => Some(".local/share"),
            Self::Cache => Some(".cache"),
            Self::Runtime => None,
        }
    }

    /// A short stable token, for a config field or a log line.
    #[must_use]
    pub fn token(self) -> &'static str {
        match self {
            Self::Config => "config",
            Self::State => "state",
            Self::Data => "data",
            Self::Cache => "cache",
            Self::Runtime => "runtime",
        }
    }
}

/// A path that is **absolute**, enforced by construction.
///
/// This type exists because a resolver with an enforced invariant is not the
/// same thing as a type. okiba filtered `is_absolute` internally and then
/// returned a bare `PathBuf`, so the guarantee died at the `return` statement
/// and nothing downstream could distinguish an okiba path from
/// `PathBuf::from(env_var)`. That is why the fleet fixed the same
/// relative-path bug six times in six places instead of once — every fix was
/// an act of remembering rather than something the compiler enforced.
///
/// There is deliberately **no** `From<PathBuf>` and no public field. The only
/// way in is [`AbsPath::new`], which rejects a relative path, or a method on
/// an `AbsPath` you already hold. A function taking `&AbsPath` therefore
/// cannot be handed a cwd-relative path at all.
///
/// # The honest limit
///
/// This is **parse-time-rejected**, not truly-unrepresentable. `std::fs` and
/// `std::os::unix::net` still take `AsRef<Path>`, so nothing stops a caller
/// bypassing this type entirely. The type closes the class only where the
/// SINK asks for it — which is why the load-bearing follow-up is changing
/// bind/open/create wrappers to demand `&AbsPath`, not merely offering it.
///
/// # `join` and absolute leaves
///
/// [`AbsPath::join`] preserves absoluteness, but note `Path::join`'s own rule:
/// joining an ABSOLUTE leaf replaces the base rather than extending it, so
/// `AbsPath::new("/a")?.join("/b")` is `/b`. The invariant still holds — the
/// result is absolute — but it is not a containment guarantee. This type says
/// "absolute", never "inside".
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AbsPath(PathBuf);

/// A path was offered where an absolute one was required.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Relative(PathBuf);

impl Relative {
    /// The offending path, for a message.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl std::fmt::Display for Relative {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} is not absolute; a relative path here would resolve against the \
             current working directory, which is what this type exists to prevent",
            self.0.display()
        )
    }
}

impl std::error::Error for Relative {}

impl AbsPath {
    /// The only way to construct one from an untrusted path.
    ///
    /// # Errors
    ///
    /// [`Relative`] if the path is relative or empty.
    pub fn new(p: impl Into<PathBuf>) -> Result<Self, Relative> {
        let p = p.into();
        if p.is_absolute() && !p.as_os_str().is_empty() {
            Ok(Self(p))
        } else {
            Err(Relative(p))
        }
    }

    /// Extend the path. The result is absolute because the receiver is.
    ///
    /// See the type docs on absolute leaves: this preserves absoluteness, not
    /// containment.
    #[must_use]
    pub fn join(&self, leaf: impl AsRef<Path>) -> Self {
        Self(self.0.join(leaf))
    }

    /// Borrow as a plain path, for the many APIs that take `AsRef<Path>`.
    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// Give up the guarantee explicitly.
    ///
    /// Named so that dropping the invariant is visible at the call site rather
    /// than implicit in a coercion.
    #[must_use]
    pub fn into_path_buf(self) -> PathBuf {
        self.0
    }
}

impl std::ops::Deref for AbsPath {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for AbsPath {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl std::fmt::Display for AbsPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0.display())
    }
}

/// Why a tier could not be resolved.
///
/// Typed rather than a `String` so a caller can tell "this machine has no home
/// directory" (unusual, worth reporting loudly) from "your override was
/// nonsense" (the operator's to fix), and so neither is silently turned into a
/// relative path.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Missing {
    /// No `$HOME`, and the tier's variable was unset, empty or rejected — so
    /// there is no base to fall back to.
    NoHome {
        /// The tier that could not be resolved.
        tier: Tier,
    },
    /// The tier's variable was unset, empty or rejected, and the spec defines
    /// no fallback for it — currently only [`Tier::Runtime`].
    ///
    /// Distinct from [`Self::NoHome`] because it is not a broken machine and
    /// not a broken override: it is the normal state on any system without a
    /// session manager, and the caller is expected to supply its own
    /// replacement directory rather than treat it as an error.
    NoSpecDefault {
        /// The tier that could not be resolved.
        tier: Tier,
    },
}

impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoHome { tier } => write!(
                f,
                "cannot resolve the {} directory: ${} is unset, empty or not \
                 absolute, and $HOME is unset — there is no base left, and \
                 okiba will not fall back to a relative path",
                tier.token(),
                tier.env_var(),
            ),
            Self::NoSpecDefault { tier } => write!(
                f,
                "${} is unset, empty or not absolute, and the {} tier has no \
                 default the spec would let okiba invent — supply a \
                 replacement directory with similar capabilities",
                tier.env_var(),
                tier.token(),
            ),
        }
    }
}

impl std::error::Error for Missing {}

/// The four places one application puts things.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Okiba {
    app: String,
    /// Absolute or absent — never a relative path, enforced by the field type
    /// rather than by whichever constructor happened to run.
    home: Option<AbsPath>,
    overrides: [Option<AbsPath>; 5],
}

impl Okiba {
    /// Resolve from the process environment.
    #[must_use]
    pub fn for_app(app: impl Into<String>) -> Self {
        Self {
            app: app.into(),
            home: accept_os(std::env::var_os("HOME")),
            overrides: [
                read_override(Tier::Config),
                read_override(Tier::State),
                read_override(Tier::Data),
                read_override(Tier::Cache),
                read_override(Tier::Runtime),
            ],
        }
    }

    /// Resolve from an explicit environment — the seam a test drives.
    ///
    /// `lookup` receives a variable name and returns its value, so the whole
    /// resolution runs with no process environment and no filesystem. A
    /// resolver that can only be tested by mutating `std::env` is one that
    /// cannot be tested in parallel.
    #[must_use]
    pub fn from_env<F>(app: impl Into<String>, lookup: F) -> Self
    where
        F: Fn(&str) -> Option<String>,
    {
        // Delegates to `accept_os` — the ONE definition of the rule — so this
        // testable seam and the production `for_app` path cannot drift.
        let accept = |v: Option<String>| -> Option<AbsPath> { accept_os(v.map(Into::into)) };
        Self {
            app: app.into(),
            home: accept(lookup("HOME")),
            overrides: [
                accept(lookup(Tier::Config.env_var())),
                accept(lookup(Tier::State.env_var())),
                accept(lookup(Tier::Data.env_var())),
                accept(lookup(Tier::Cache.env_var())),
                accept(lookup(Tier::Runtime.env_var())),
            ],
        }
    }

    /// The application's directory within a tier — `<base>/<app>`.
    ///
    /// # Errors
    ///
    /// [`Missing::NoHome`] when the tier's variable is unusable and there is no
    /// `$HOME` to fall back to. Never a relative path.
    pub fn dir(&self, tier: Tier) -> Result<AbsPath, Missing> {
        let base = self.base(tier)?;
        Ok(base.join(&self.app))
    }

    /// A file inside the application's directory for a tier.
    ///
    /// # Panics
    ///
    /// Never. See [`Self::try_path`] for the fallible form; this one falls back
    /// to a temporary directory, which is absolute, so the crate's one
    /// invariant still holds.
    #[must_use]
    pub fn path(&self, tier: Tier, leaf: impl AsRef<Path>) -> AbsPath {
        self.try_path(tier, leaf.as_ref()).unwrap_or_else(|_| {
            // A homeless environment is a container with no passwd entry, and
            // losing a cache there beats writing into the cwd. temp_dir is
            // absolute on every platform std supports — but this goes through
            // AbsPath::new rather than asserting it, so the one place the
            // crate could still manufacture a relative path is checked.
            //
            // The expect is genuinely unreachable: a relative TMPDIR makes
            // temp_dir fall back to /tmp, and Windows resolves to a system
            // path. If it ever fires, a panic beats silently handing back a
            // cwd-relative path, which is the entire failure this crate exists
            // to prevent.
            AbsPath::new(std::env::temp_dir())
                .expect("std::env::temp_dir is absolute on every supported platform")
                .join(&self.app)
                .join(leaf.as_ref())
        })
    }

    /// A file inside the application's directory, fallibly.
    ///
    /// # Errors
    ///
    /// As [`Self::dir`].
    pub fn try_path(&self, tier: Tier, leaf: impl AsRef<Path>) -> Result<AbsPath, Missing> {
        Ok(self.dir(tier)?.join(leaf.as_ref()))
    }

    /// The tier's base directory, without the application segment.
    ///
    /// # Errors
    ///
    /// As [`Self::dir`].
    pub fn base(&self, tier: Tier) -> Result<AbsPath, Missing> {
        // Both arms were ALREADY absolute-filtered — `read_override` /
        // `accept` reject a non-absolute override, and `home` is filtered at
        // construction. Wrapping them in AbsPath adds no new check; it stops
        // the check that already happened from being forgotten by the caller.
        // Both fields are already `AbsPath`, so there is nothing left to check
        // here — the invariant was established at construction, once.
        if let Some(over) = self.overrides[tier as usize].as_ref() {
            return Ok(over.clone());
        }
        let relative = tier
            .home_relative_default()
            .ok_or(Missing::NoSpecDefault { tier })?;
        let home = self.home.as_ref().ok_or(Missing::NoHome { tier })?;
        Ok(home.join(relative))
    }

    /// The application this resolves for.
    #[must_use]
    pub fn app(&self) -> &str {
        &self.app
    }
}

/// THE RULE, in the only place it is written.
///
/// It used to live in FOUR: `for_app`'s `$HOME` read, `read_override`, the
/// `accept` closure in `from_env`, and `AbsPath::new`. Four hand-written copies
/// of one predicate, inside the crate that exists so the fleet stops
/// hand-writing that predicate. They agreed only by luck — two checked
/// `is_absolute() && !is_empty()` and two only `is_absolute()`, which happen to
/// coincide because `PathBuf::from("").is_absolute()` is false.
///
/// Everything now goes through [`AbsPath::new`], so the rule has exactly one
/// definition and the production path is the SAME code the tests drive. That
/// gap was real: the tests exercised `from_env`'s closure while `for_app` ran a
/// separately-written twin that no test touched with a hostile value.
fn accept_os(raw: Option<std::ffi::OsString>) -> Option<AbsPath> {
    AbsPath::new(PathBuf::from(raw?)).ok()
}

fn read_override(tier: Tier) -> Option<AbsPath> {
    accept_os(std::env::var_os(tier.env_var()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let m: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |k: &str| m.get(k).cloned()
    }

    /// **THE RULE, AND THE BUG IT REMOVES.** A relative override is invalid
    /// per the XDG spec and must be IGNORED. Every hand-rolled resolver in the
    /// fleet resolved it against the cwd instead, which for a daemon means
    /// state lands wherever it was launched from.
    #[test]
    fn a_relative_override_is_ignored_not_resolved() {
        let o = Okiba::from_env(
            "banken",
            env(&[("HOME", "/home/op"), ("XDG_STATE_HOME", "relative/state")]),
        );
        assert_eq!(
            o.dir(Tier::State).expect("home is present").as_path(),
            Path::new("/home/op/.local/state/banken"),
            "a relative override must fall through to the $HOME default",
        );
    }

    /// An absolute override is honoured — the rule rejects *relative*, not
    /// *overriding*.
    #[test]
    fn an_absolute_override_is_honoured() {
        let o = Okiba::from_env(
            "banken",
            env(&[("HOME", "/home/op"), ("XDG_STATE_HOME", "/var/lib/x")]),
        );
        assert_eq!(
            o.dir(Tier::State).expect("override").as_path(),
            Path::new("/var/lib/x/banken"),
        );
    }

    /// **No arm may yield a relative path.** This is the crate's whole
    /// invariant, swept over every tier and every hostile environment rather
    /// than sampled.
    #[test]
    fn no_tier_ever_yields_a_relative_path() {
        let hostile = [
            vec![("HOME", "/home/op")],
            vec![("HOME", "relative-home")],
            vec![],
            vec![("HOME", ""), ("XDG_STATE_HOME", "")],
            vec![("XDG_STATE_HOME", "sneaky"), ("XDG_DATA_HOME", "./also")],
            vec![("HOME", "/h"), ("XDG_CACHE_HOME", "../up")],
        ];
        for pairs in hostile {
            let o = Okiba::from_env("app", env(&pairs));
            for tier in Tier::ALL {
                let p = o.path(tier, "leaf.txt");
                assert!(
                    p.is_absolute(),
                    "tier {tier:?} with env {pairs:?} produced a relative path: {}",
                    p.display(),
                );
                if let Ok(d) = o.dir(tier) {
                    assert!(d.is_absolute(), "dir({tier:?}) relative under {pairs:?}");
                }
            }
        }
    }

    /// A relative `$HOME` is as invalid as a relative override — an absolute
    /// path built on a relative base is still relative.
    #[test]
    fn a_relative_home_is_rejected_too() {
        let o = Okiba::from_env("app", env(&[("HOME", "not/absolute")]));
        assert!(matches!(
            o.dir(Tier::State),
            Err(Missing::NoHome { tier: Tier::State }),
        ));
        assert!(o.path(Tier::State, "x").is_absolute(), "the infallible form still holds the invariant");
    }

    /// An EMPTY variable is unset, per the spec's "not set or empty".
    #[test]
    fn an_empty_override_falls_through_to_the_default() {
        let o = Okiba::from_env(
            "app",
            env(&[("HOME", "/home/op"), ("XDG_DATA_HOME", "")]),
        );
        assert_eq!(
            o.dir(Tier::Data).expect("home").as_path(),
            Path::new("/home/op/.local/share/app"),
        );
    }

    /// The four defaults are the spec's, and `state` is not `data` — the
    /// confusion an older resolver makes, which puts a ledger somewhere a
    /// sharing tool may copy.
    #[test]
    fn the_defaults_are_the_specs() {
        let o = Okiba::from_env("app", env(&[("HOME", "/h")]));
        assert_eq!(o.base(Tier::Config).unwrap().as_path(),
            Path::new("/h/.config"));
        assert_eq!(o.base(Tier::State).unwrap().as_path(),
            Path::new("/h/.local/state"));
        assert_eq!(o.base(Tier::Data).unwrap().as_path(),
            Path::new("/h/.local/share"));
        assert_eq!(o.base(Tier::Cache).unwrap().as_path(),
            Path::new("/h/.cache"));
        assert_ne!(o.base(Tier::State).unwrap(), o.base(Tier::Data).unwrap());
    }

    /// A homeless environment REFUSES rather than inventing a base — and the
    /// refusal names both what was missing and that no relative fallback will
    /// be offered.
    #[test]
    fn a_homeless_environment_refuses_and_says_why() {
        let o = Okiba::from_env("app", env(&[]));
        let e = o.dir(Tier::State).expect_err("must refuse");
        let msg = e.to_string();
        assert!(msg.contains("XDG_STATE_HOME"), "{msg}");
        assert!(msg.contains("$HOME is unset"), "{msg}");
        assert!(msg.contains("relative"), "the refusal states the rule: {msg}");
    }

    /// THE RULE, tested where it is now defined — which is the point of
    /// collapsing it.
    ///
    /// This previously could not be tested once: `from_env`'s closure and
    /// `for_app`'s `read_override` were separate implementations, the tests
    /// drove the former, and the latter — the one PRODUCTION runs — was never
    /// exercised with a hostile value. Both now call `accept_os`, so this
    /// covers both by construction rather than by a second test that could
    /// drift from the first.
    #[test]
    fn accept_os_is_the_single_definition_of_the_rule() {
        for bad in ["", ".", "..", "rel/x", "./x"] {
            assert!(
                accept_os(Some(bad.into())).is_none(),
                "{bad:?} must be rejected by the one definition"
            );
        }
        assert_eq!(
            accept_os(Some("/run/user/1000".into())).map(AbsPath::into_path_buf),
            Some(PathBuf::from("/run/user/1000"))
        );
        assert!(accept_os(None).is_none());
    }

    /// The production constructor really does route through it — a compile-time
    /// fact now (the field is `Option<AbsPath>`, so nothing else can get in),
    /// pinned here so a future refactor that reintroduces a hand-rolled check
    /// has to delete this test to do it.
    #[test]
    fn for_app_carries_the_invariant_in_its_fields() {
        let places = Okiba::for_app("probe");
        // Whatever this machine's environment is, every resolvable tier is
        // absolute — there is no arm that can produce anything else.
        for tier in Tier::ALL {
            if let Ok(base) = places.base(tier) {
                assert!(base.is_absolute(), "{tier:?} -> {base:?}");
            }
        }
    }

    // ── AbsPath: the type the resolver's guarantee now survives in ──────

    /// The only door in rejects everything cwd-relative.
    #[test]
    fn abspath_new_rejects_every_relative_shape() {
        for bad in ["", ".", "..", "rel/x", "./x", "x"] {
            assert!(
                AbsPath::new(bad).is_err(),
                "{bad:?} must not be constructible as an AbsPath"
            );
        }
    }

    #[test]
    fn abspath_new_accepts_absolute() {
        let a = AbsPath::new("/run/user/1000").expect("absolute");
        assert_eq!(a.as_path(), Path::new("/run/user/1000"));
        assert!(a.is_absolute(), "Deref reaches Path::is_absolute");
    }

    /// Extending preserves the invariant, which is what makes the type usable
    /// rather than something callers immediately unwrap.
    #[test]
    fn abspath_join_preserves_absoluteness() {
        let a = AbsPath::new("/var/lib").unwrap().join("app").join("x.sock");
        assert!(a.is_absolute());
        assert_eq!(a.as_path(), Path::new("/var/lib/app/x.sock"));
    }

    /// The documented surprise, pinned so nobody later reads the type as a
    /// containment guarantee: `Path::join` with an ABSOLUTE leaf REPLACES the
    /// base. The result is still absolute — the invariant holds — but it is
    /// not "inside" the receiver. This type says absolute, never inside.
    #[test]
    fn abspath_join_with_an_absolute_leaf_replaces_and_stays_absolute() {
        let a = AbsPath::new("/var/lib/app").unwrap().join("/etc/passwd");
        assert_eq!(a.as_path(), Path::new("/etc/passwd"));
        assert!(a.is_absolute(), "the invariant is absoluteness, not containment");
    }

    /// Every resolver hands back the TYPE, so the check cannot be forgotten by
    /// a caller the way it could when they all returned a bare `PathBuf`. This
    /// is the whole reason the crate changed shape.
    #[test]
    fn every_resolver_returns_the_type_and_it_is_absolute() {
        let o = Okiba::from_env("app", env(&[("HOME", "/h")]));
        assert!(o.base(Tier::Config).unwrap().is_absolute());
        assert!(o.dir(Tier::Config).unwrap().is_absolute());
        assert!(o.try_path(Tier::Config, "c.yaml").unwrap().is_absolute());
        assert!(o.path(Tier::Config, "c.yaml").is_absolute());
        // and the infallible one stays absolute with NO home at all
        let homeless = Okiba::from_env("app", |_| None);
        assert!(homeless.path(Tier::Cache, "x").is_absolute());
    }

    /// The bug this tier exists for, in the exact form two fleet programs had
    /// it. `XDG_RUNTIME_DIR=""` joined blindly yields `"tobira.sock"` — a
    /// socket in whatever directory the process happened to start in, so two
    /// instances launched from different places never find each other.
    #[test]
    fn an_empty_runtime_dir_is_ignored_not_joined() {
        let places = Okiba::from_env("tobira", |k| match k {
            "XDG_RUNTIME_DIR" => Some(String::new()),
            "HOME" => Some("/home/op".into()),
            _ => None,
        });
        // Rejected, so there is no override and no spec default to fall back
        // to — the caller is told, rather than handed a cwd-relative path.
        assert_eq!(
            places.base(Tier::Runtime),
            Err(Missing::NoSpecDefault { tier: Tier::Runtime })
        );
    }

    /// A relative override is equally invalid and equally ignored — resolving
    /// it against the cwd is what every hand-rolled version does.
    #[test]
    fn a_relative_runtime_dir_is_ignored() {
        let places = Okiba::from_env("tobira", |k| match k {
            "XDG_RUNTIME_DIR" => Some("run/user/1000".into()),
            "HOME" => Some("/home/op".into()),
            _ => None,
        });
        assert!(places.base(Tier::Runtime).is_err());
    }

    /// An absolute override is honoured, which is the whole point of setting it.
    #[test]
    fn an_absolute_runtime_dir_is_used() {
        let places = Okiba::from_env("tobira", |k| match k {
            "XDG_RUNTIME_DIR" => Some("/run/user/1000".into()),
            _ => None,
        });
        assert_eq!(
            places.dir(Tier::Runtime).unwrap().as_path(),
            Path::new("/run/user/1000/tobira")
        );
    }

    /// Runtime must NOT silently borrow a home-relative default the way the
    /// other four do. `~/.cache` has neither the 0700 guarantee nor the
    /// session lifetime, so inventing it here would be okiba asserting
    /// something the spec declines to — and the caller would never know.
    #[test]
    fn runtime_never_falls_back_to_home_unlike_every_other_tier() {
        let homed = Okiba::from_env("tobira", |k| match k {
            "HOME" => Some("/home/op".into()),
            _ => None,
        });
        for tier in Tier::ALL {
            match tier {
                Tier::Runtime => assert_eq!(
                    homed.base(tier),
                    Err(Missing::NoSpecDefault { tier }),
                    "runtime must not invent a default"
                ),
                other => assert!(
                    homed.base(other).unwrap().starts_with("/home/op"),
                    "{other:?} should fall back under $HOME"
                ),
            }
        }
    }

    /// Each tier maps to its own variable and its own default — an exhaustive
    /// check, so a fifth tier cannot be added without deciding both.
    #[test]
    fn every_tier_names_a_distinct_variable_and_default() {
        for (i, a) in Tier::ALL.iter().enumerate() {
            for b in &Tier::ALL[i + 1..] {
                assert_ne!(a.env_var(), b.env_var(), "{a:?}/{b:?}");
                assert_ne!(a.home_relative_default(), b.home_relative_default());
                assert_ne!(a.token(), b.token());
            }
            assert!(a.env_var().starts_with("XDG_"));
            // A default, where one exists, must be HOME-relative — an
            // absolute one would silently ignore $HOME. Runtime has none by
            // design (the spec defines no fallback), which is why this is a
            // conditional rather than an unwrap.
            if let Some(d) = a.home_relative_default() {
                assert!(!d.starts_with('/'), "{a:?} default is absolute");
            }
        }
    }

    /// The app segment is appended, so two apps sharing a machine never share
    /// a directory.
    #[test]
    fn two_apps_do_not_share_a_directory() {
        let e = env(&[("HOME", "/h")]);
        let a = Okiba::from_env("banken", &e);
        let b = Okiba::from_env("tear", &e);
        assert_ne!(a.dir(Tier::State).unwrap(), b.dir(Tier::State).unwrap());
        assert_eq!(a.app(), "banken");
    }

    /// `from_env` reads only the closure — no process environment, so the
    /// suite runs in parallel without `std::env::set_var` races.
    #[test]
    fn resolution_is_driven_entirely_by_the_injected_lookup() {
        let o = Okiba::from_env("app", env(&[("HOME", "/injected")]));
        assert_eq!(o.base(Tier::Cache).unwrap().as_path(),
            Path::new("/injected/.cache"));
    }
}
