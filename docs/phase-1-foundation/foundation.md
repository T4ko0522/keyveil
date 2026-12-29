# プロジェクト基盤

- [x] 開発用 Flake に Flowmark、nixfmt、deadnix、Rustfmt、Clippy を導入する。
- [x] [本実装](../../Cargo.toml) と [PoC](../../poc/Cargo.toml) の Cargo Workspace を分け、ルートの Flake を共有する。
- [x] CI を整え、Rune のリビジョンを固定する。
- [x] 表示・認証・実行の状態を分け、要求 ID、接続、期限、表示権を検証する。
- [x] IPC 型、TOML 設定、日本語・英語、診断ログの許可項目を定義する。

## 開発コマンド

- ルートでは `nix develop`、`poc/` では `nix develop ..` で同じ開発環境に入る。
- `nix fmt` で Markdown を Flowmark、Nix を nixfmt で整形する。
- `nix develop -c deadnix --fail .` で Nix の未使用変数を検出する。
- Rust の変更後は対象のディレクトリで `cargo fmt --check` と `cargo clippy -- -D warnings` を実行する。

## 完了条件

UI や実機を使わずに要求管理と設定を検証できる。

[設定例](../../prompts/distribution/config.toml)にある項目を `$XDG_CONFIG_HOME/keyveil/config.toml`（既定 `~/.config/keyveil/config.toml`）から読み、不正なキーは拒否する。仕様の logging、audit、agent_sudo に加え、theme の background ・ foreground は RGBA 配列、radius は角丸、animation は真偽値。`[theme]` の `font_size` は文字サイズ（8〜20 px、既定 11）、`width` は左右の装飾を除く展開時の幅（380〜1200 px、既定 604）。touch.waiting_file は明示指定時だけ監視する。診断は daemon から数値 ID、定義済みイベント、経過時間だけを送る。

表示は OverlayState、認証と実行は LaunchGate の別々の状態で扱う。表示権の失効と要求の競合は daemon のテストで、開始確認と終了結果は非特権プロセスで検証した。初期の引数テストでは環境エラーのため実装前の失敗を確認できていない。
