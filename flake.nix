{
  description = "Okiba (置き場) — the place where a program puts things: XDG tiers resolved correctly, with a relative override ignored rather than resolved against the cwd";

  inputs.substrate.url = "github:pleme-io/substrate";

  outputs =
    { substrate, ... }:
    substrate.rust.library {
      src = ./.;
    };
}
