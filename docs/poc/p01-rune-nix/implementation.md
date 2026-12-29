# P01　Rune と Nix の検証

2026-12-19、Nix 開発環境の rustc 1.99.1 で `cargo check -p keyveil-overlay --features rune-ui --bin keyveil-preview` 成功。Git revision は Cargo manifest と lockfile に固定した。

`nix build --no-link .#preview` に成功し、開発シェル外で `nix run .#preview -- --scene agent --snap /tmp/keyveil-agent.png` により PNG を確認した。この検証では Nix ラッパーで Noto Sans CJK JP を供給した。[現在の配布フォント](../../phase-2-overlay/overlay.md#フォントの配布)は IBM Plex Sans JP と OpenMono。計測値は [P13](../p13-performance/implementation.md) に記録した。

2026-12-20、開発シェル外で Nix の preview を[仮想 2 出力の Sway](../p03-input-region/implementation.md#仮想-2-出力での切替)上に起動し、描画と操作を確認した。
