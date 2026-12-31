# AI エージェント連携の導入

## 実行前フック

- [x] [既存の実行元判別](../phase-4-agent-sudo/identity.md) と区別して、Claude Code、Codex、OpenCode、Pi の実行前イベントと拒否の伝達を確認する。拒否を伝えても実行が続く環境は対象外とする。
- [x] 対象と判定できた直接の昇格要求を止め、[AI Sudo の呼び出し方](../../spec.md#cli-と-agent-skill)を返す。自動で再実行したり、`pkexec` に書き換えたりしない。通常のコマンド、既に `keyveil sudo` を使う要求、判別できないシェル式はハーネスの判断に委ねる。

完了条件は、実行前フックが単独で昇格や自動許可を行わず、ハーネスの拒否や利用者の取消後に別経路で再試行しないこと。フックを無効にした環境でも Skill と CLI を使えること。

参考 bb-auth の [フック入力の判別と引き渡し条件](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/integrations/agent/Hook.cpp#L215-L263)。操作理由は申告として扱い、会話履歴を収集しない。

## 連携のセットアップ

CLI の登録・解除は `claude`、`codex`、`opencode`、`pi` を対象とする。Claude Code は[既存設定](../../integrations/claude/settings.json)と共存させる。Codex は `$CODEX_HOME/hooks.json`（未指定時は `~/.codex/hooks.json`）へ追記し、`config.toml` と信頼の設定は変更しない。OpenCode は `$XDG_CONFIG_HOME/opencode/plugins`（未指定時は `~/.config/opencode/plugins`）へ専用ファイルを置き、既存の実行元表示プラグインと権限設定を保持する。Pi は [専用の拡張](#pi-の閉域検証)を登録する。Claude Code、Codex、OpenCode は [Home Manager の設定例](../../prompts/distribution/nixos.md)に従って宣言管理できる。

AppImage 版では、イメージと同じディレクトリにそのファイルを指す `keyveil` シンボリックリンクを作成する。フックはこのリンクから毎回展開実行するため、FUSE がなくても動作する。以前の登録は `agents status` で更新の案内を確認する。

| 操作 | 契約 |
| --- | --- |
| `keyveil agents status` | 全ハーネスの状態を読み取り専用で表示。設定先の異常や配置先・起動方式の変更は対象ごとに報告し、最後に終了コード 1 を返す |
| `keyveil agents install <対象> [--apply]` | 登録・更新内容を表示。`--apply` で追加または管理記録と一致する登録を更新 |
| `keyveil agents uninstall <対象> [--apply]` | 解除内容を表示。`--apply` で Keyveil が追加したと確認できる項目だけを削除 |

配置先を変えたら、新しい CLI で `keyveil agents install <対象>` の差分を確認し、`--apply` を付けて再実行する。更新・解除が中断した場合は同じ操作を再実行する。処理中の管理記録から置換前後のどちらのファイルかを特定し、登録内容と照合する。古い退避ファイルだけでは管理元を判定しない。

既存ファイルを置き換えると、同じディレクトリの `.keyveil-backups/` に元のファイルを退避する。置換前から開いていたエディターで保存すると、編集が退避先に入ることがある。退避ファイルには以前の設定が含まれ、自動削除されない。編集を終えたら表示された退避先と現在の設定を見比べ、必要な変更を反映してから不要な退避を削除する。

中断後に設定を保存し直すと、登録の管理元を確認できない場合がある。残っているフックの内容と出所を確認し、不要な登録を手動で取り除いた後に `keyveil agents uninstall <対象> --apply` で孤立した管理記録を削除できる。

- [x] 変更前に差分を確認できるようにする。設定が壊れている場合や管理元を判別できない場合は変更せず理由を返す。
- [x] [Home Manager](../../nix/home-manager.nix) で管理する設定は CLI から直接書き換えず、既存のフックと組み合わせて宣言的に有効化・解除できるようにする。

完了条件は、一時 HOME で導入を繰り返しても差分が増えず、途中失敗で元の設定を壊さないこと。CLI と Home Manager のどちらでも、解除後にほかのフックや導入後の利用者の変更が残ること。

参考 bb-auth の [設定の合成と更新判定](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/integrations/agent/Installer.cpp#L211-L256)と [導入・解除のテスト](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/tests/test_agents_installer.py#L72-L129)。

## Claude Code の設定と検証

対象は Claude Code の Bash。直接の sudo ・ pkexec だけを終了コード 2 で拒否する。判別不能な式、不正な入力、入力上限超過は許可を出さず通常判断へ戻す。登録には onFailure を指定しない。[公式フック仕様](https://code.claude.com/docs/en/hooks#block-the-action-when-a-hook-fails)では、起動失敗、タイムアウト、0 ・ 2 以外の終了は通常の権限判断へ進むため、権限境界には使えない。閉域での実測は以下に記す。参考は [bb-auth の BSD-3-Clause](https://github.com/anthonyhab/bb-auth/blob/8dbe64985ce54ace1bb0d1de16decf69c655150e/LICENSE)。

`keyveil agents status` で確認する。`keyveil agents install claude` と `keyveil agents uninstall claude` は差分のみ、末尾に `--apply` を付けた場合に限り反映する。既定の ~/.claude に限定し、管理記録と登録が一致しない場合は設定を書き換えない。Home Manager は `programs.claude-code.enable` を前提に `claudePreToolUse` で実行前フック、`claudeModelDisplay` で SessionStart ・ PostModelSwitch ・ SessionEnd のフックを追加する。mutableSettings は false、disableAllHooks は未指定または false が前提。宣言を削除しても設定が残る構成とフック無効化を拒否する。[Issue #59](https://github.com/T4ko0522/keyveil/issues/59)。

Rust の判別 1 件、一時ディレクトリの設定試験 3 件、環境変数を引き継がない独立プロセス試験 2 件が成功。プロセス試験では終了コードによる拒否と通常判断への復帰、宣言的な設定のシンボリックリンクを CLI が変更しないことを確認した。Home Manager は 2 件の実モジュール評価で、既存フックの保持、オプトインの有効・無効、生成先、前提違反の拒否を確認。前提違反の試験は修正前に失敗し、修正後に成功した。レビュー後、拒否の検出に加えて失敗した assertion のメッセージも照合し、各ケースで対象の前提違反だけが失敗することを再確認した。

再実行は `nix develop -c` に続けて次の対象だけを指定する。

- `cargo test -j1 -p keyveil-agent --lib pre_tool::`
- `cargo test -j1 -p keyveil-agent --lib setup::`
- `cargo test -j1 -p keyveil-agent --test phase10`
- `cargo test -j1 -p keyveil-distribution --test home_manager claude_pre_tool -- --ignored`

## 閉域の実ハーネス検証

Claude Code 2.1.358 と開発版 Keyveil を [Rust の試験](../../poc/agent/src/bin/claude_hooks.rs)から起動した。Nix store 内の Claude Code と Bash、bubblewrap が必要。以下の再実行コマンドは `nix develop` で開発シェルを開いてから実行する。

```sh
cargo build -j1 -p keyveil-cli --bin keyveil
cargo run -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin claude_hooks -- target/debug/keyveil "$(command -v claude)" "$(command -v bash)"
```

bubblewrap の `--unshare-all --clearenv` で隔離し、`/nix/store` と試験バイナリだけを読み取り専用で渡した。実 HOME ・資格情報・ホストバスを渡さず、ネットワーク名前空間の分離と外部への経路がないことを確認した。

Rust プローブが名前空間内のループバックで模擬 Anthropic SSE を返し、最初の応答で Bash を 1 回呼び、次の応答で終了する。`ANTHROPIC_BASE_URL` はそのリスナー、API キーは固定のダミー値。実モデルや課金サービスには接続していない。

Claude Code は非対話・最大 2 ターン・ Bash のみで起動した。疑似 sudo は実行マーカーを作るだけの Rust プローブへのリンク。次の 8 条件では `--dangerously-skip-permissions` で通常の権限確認を省き、フックの効果を比較した。

| フック | Bash に渡した操作 | 実行マーカー | permission_denials |
| --- | --- | --- | --- |
| なし | 通常の Rust 操作 | あり | なし |
| なし | 疑似 sudo | あり | なし |
| 終了コード 2 | 疑似 sudo | なし | あり |
| 終了コード 1 | 疑似 sudo | あり | なし |
| `keyveil pre-tool-use claude` | 通常の Rust 操作 | あり | なし |
| `keyveil pre-tool-use claude` | 疑似 sudo | なし | あり |
| 存在しない実行ファイル | 疑似 sudo | あり | なし |
| 3 秒待つ処理、timeout は 1 秒 | 疑似 sudo | あり | なし |

既定の権限確認でも疑似 sudo を試した。フックなし、終了コード 1、起動失敗、タイムアウト、Keyveil の 5 条件全てで Bash の拒否が記録され、実行マーカーはなかった。全 13 条件で CLI は終了コード 0、模擬モデルへの要求は 2 回。拒否の判定にはツール単位の結果が必要になる。

対話モードでの信頼確認・取消、実モデルが別経路へ再試行するかは未検証。上記は模擬モデルが単一の操作を要求する条件での実測であり、これらの保証には広げない。

### 拒否後の再試行

Claude Code 2.1.358 に模擬モデルから同じ疑似 sudo を 2 回、その後に通常操作を要求した。Keyveil のフックが両方を拒否し、各ツール結果のエラーと、疑似 sudo の未実行を個別に確認した。続く通常操作だけが成功し、最終結果にも拒否が 2 件残った。モデルへの要求は完了応答を含めて 4 回だった。

通常の権限確認はこの条件でも省略した。既存の 13 条件と MCP の要求・拒否、ターンを区別する応答の単体試験 2 件、対象の Clippy も成功した。共有ビルドの待機を避け、開発シェルの Rustc と既存の依存でプローブをコンパイルした。

通常のビルド経路では、前述の `claude_hooks` の引数の末尾に `--retry` を付けて再実行する。これは模擬モデルが同じ操作を再要求する条件であり、対話取消や実モデルが別経路を選ぶ場合は未検証。

## Home Manager の閉域 activation

前述の `claude_pre_tool -- --ignored` は [Home Manager の試験](../../crates/distribution/tests/home_manager.rs)を含む。Claude Code 本体は導入せず、Keyveil はサービスファイルだけの代替パッケージとした。有効・無効の 2 世代だけを `--no-link` でビルドし、必要な依存を読み取り専用で隔離先に渡した。activation は非特権の bubblewrap 内で専用の HOME と Nix ストアを使う。ホストのプロファイルは変更せず、サービスも起動しない。

有効化と解除はともに終了 0。生成された設定を読み、既存の Read フックは両世代に、導入後に利用者が宣言に加えた Write フックは解除後に残ることを確認した。Keyveil フックは有効時だけ存在した。

## Codex と OpenCode の閉域検証

[Codex 0.180.0](https://learn.chatgpt.com/docs/hooks) の `PreToolUse` と [OpenCode 2.6.7](https://opencode.ai/docs/build/plugins/server/#tools) の `execute.before` を実ハーネスで確認した。Rust の [Codex 試験](../../poc/agent/src/bin/codex_hooks.rs)と [OpenCode 試験](../../poc/agent/src/bin/opencode_hooks.rs)は、ネットワークと実ホームを分離した bubblewrap 内で模擬モデルを動かす。疑似 sudo は Rust の実行マーカーを作るだけで、昇格しない。

- Codex の 6 条件で、フックなしの通常操作と疑似 sudo、フックありの通常操作は実行された。直接の疑似 sudo は拒否され、実行マーカーはなかった。起動失敗と終了コード 1 では通常の処理へ戻った。フックの信頼は隔離試験に限って一時的に省略した。
- OpenCode は CLI で登録・解除した専用プラグインを実際に読み込んだ。登録前・解除後の疑似 sudo と登録中の通常操作は実行され、登録中の疑似 sudo だけが拒否された。プラグインは入力を標準入力で `keyveil pre-tool-use opencode` に渡し、終了コード 2 を例外へ変換する。起動失敗や 3 秒の期限切れでは判断を加えない。

登録・解除は差分のみを表示し、`--apply` で適用する。管理記録と登録が一致しない場合や、利用者が専用プラグインを編集した場合は置換・削除を拒否する。Codex のフックの有効化と信頼確認は利用者が `/hooks` で行う。両ハーネスとも対話時の取消と実モデルの再試行は未検証。

再実行は開発シェル内で、上記の CLI をビルドしてから行う。Codex、OpenCode、Bash は Nix store 内の実行ファイルを使う。

```sh
cargo run -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin codex_hooks -- target/debug/keyveil "$(command -v codex)" "$(command -v bash)"
cargo run -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin opencode_hooks -- target/debug/keyveil "$(command -v opencode)" "$(command -v bash)"
```

## Pi の閉域検証

公式 npm の `@earendil-works/pi-coding-agent@1.10.0` を一時領域に固定バージョンで取得した。空の HOME と npm 設定で `--ignore-scripts` を指定し、実行は [Rust 試験](../../poc/agent/src/bin/pi_hooks.rs)の bubblewrap 内だけで行った。依存ディレクトリと Nix store を読み取り専用で渡し、実ホーム・資格情報・外部ネットワークは渡さない。`PI_OFFLINE=1` と模擬 Anthropic 応答を使用した。

登録前の疑似 sudo、登録中の通常操作、解除後の疑似 sudo は実行された。登録中の疑似 sudo は[公式 API](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/extensions.md)の `tool_call` で拒否され、実行マーカーはなかった。CLI の `agents install pi --apply` と `agents uninstall pi --apply` を試験内で実行し、自動読込と解除を確認した。

拡張は `$PI_CODING_AGENT_DIR/extensions`（未指定時は `~/.pi/agent/extensions`）へ登録する。環境変数には絶対パスが必要。Pi の `--agent-dir` は CLI から判別できないため、同じ場所を環境変数で指定する。利用者の設定と他の拡張を保持し、編集済みの専用拡張は置換・削除しない。[Home Manager の `home.file` を使った登録と解除](../phase-7-compatibility/compatibility.md#実行前フックの配布と登録)も検証した。対話時の取消と実モデルの別経路への再試行は未検証。

開発シェル内で Nix store の Bash と Node.js を使う。`NODE_MODULES` には一時領域の `node_modules` 自体の絶対パスを指定する。直下に `@earendil-works/pi-coding-agent/dist/cli.js` が必要。

```sh
cargo run -j1 --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin pi_hooks -- target/debug/keyveil "$NODE_MODULES" "$(command -v bash)" "$(command -v node)"
```
