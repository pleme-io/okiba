# okiba (置き場)

**The place where a program puts things.**

```rust
use okiba::{Okiba, Tier};

let places = Okiba::for_app("banken");
let ledger = places.path(Tier::State, "glass.jsonl");
assert!(ledger.is_absolute());   // always — there is no arm that isn't
```

Four XDG tiers — `Config`, `State`, `Data`, `Cache` — resolved correctly once.

## The rule everyone forgets

> All paths set in these environment variables must be absolute. If an
> implementation encounters a relative path in any of these variables it should
> consider the path invalid and **ignore it**.
> — XDG Base Directory Specification

Measured across the pleme-io fleet on 2026-08-12: three hand-rolled resolvers in
three repos — `tear-daemon`'s praca store, `escriba`'s plugin directory,
`banken`'s break-glass ledger — and **none of the three honoured it**. Each did
`PathBuf::from(env_var)` and used whatever came back.

So a relative `XDG_STATE_HOME` gets resolved against the current working
directory. For a daemon that's wherever it happened to be launched from. For an
audit ledger it means the record of a privileged action lands somewhere that
depends on the operator's shell at the time — which is an audit trail you can't
audit.

tear's went further: `PathBuf::from(".")` when `HOME` was unset. Durable state in
the cwd, by construction.

## The invariant

**Every returned path is absolute, or the call fails.** There is no arm that
yields a relative path — `dir()` and `try_path()` return `Result` and refuse;
`path()` is infallible and falls back to an absolute temp directory rather than
inventing a relative one. A homeless container loses its cache; it does not
silently write state into the cwd.

`no_tier_ever_yields_a_relative_path` sweeps every tier across six hostile
environments rather than sampling one.

## Why not `dirs` / `directories`

Those resolve platform conventions and are good at it. They also hand back
whatever `XDG_STATE_HOME` contains. The rule this crate enforces — *reject a
relative override rather than resolve it* — is the one they leave to the caller,
which is precisely the one every caller forgot.

## Testable without touching the process environment

```rust
let places = Okiba::from_env("app", |k| match k {
    "HOME" => Some("/home/op".into()),
    _ => None,
});
```

`from_env` takes the whole environment as a closure, so the suite runs in
parallel with no `std::env::set_var` races. A resolver that can only be tested
by mutating global state is one that can't be tested properly.

## `State` is not `Data`

`XDG_STATE_HOME` was added to the spec years after the others, so older
resolvers reach for `data` and mix durable state in with shareable data. Worse
is `cache`: that tier is something a system cleaner may delete at any moment, so
putting a ledger there makes losing it *correct behaviour* by somebody else's
tool.

## License

MIT
