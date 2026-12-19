# プロジェクト基盤

- [x] 開発用 Flake に Flowmark、nixfmt、deadnix、Rustfmt、Clippy を導入する。
- [x] [本実装](../../Cargo.toml) と [PoC](../../poc/Cargo.toml) の Cargo Workspace を分け、ルートの Flake を共有する。
- [ ] CI を整え、Rune のリビジョンを固定する。
- [ ] 表示・認証・実行の状態を分け、要求 ID、接続、期限、表示権のテストを先に書く。
- [ ] IPC 型、TOML 設定、日本語・英語、診断ログの許可項目を定義する。

## 開発コマンド

- ルートでは `nix develop`、`poc/` では `nix develop ..` で同じ開発環境に入る。
- `nix fmt` で Markdown（`docs/README.me` を含む）と Nix を整形する。
- `nix develop -c deadnix --fail .` で Nix の未使用変数を検出する。
- Rust の crate 作成後は対象のディレクトリで `cargo fmt --check` と `cargo clippy -- -D warnings` を実行する。

## 完了条件

UI や実機を使わずに要求管理と設定を検証できる。
