# Phase 4　AI Sudo と実行履歴

表示権と CLI、履歴を接続した。非特権プロセスで起動条件を検証。実 sudo は無効。コマンドは専用のコードブロックに表示する。

- [作業項目と完了条件](agent-sudo.md)
- [関連する製品仕様](../../keyveil-spec.md)

[実行元の判別設計](identity.md) で [Codex Desktop の判別不具合](https://github.com/T4ko0522/keyveil/issues/7) を修正。対象テスト 40 件が通過し、実セッションで OpenAI と設定モデルの推定を確認。Wayland 実画面でも OpenAI アイコンと推定モデルが履歴に一致。推定ラベルを外し、失敗後もモデル名が残ることを実画面で確認した。

app-server の `-c` とユーザー設定を併用する回帰テストを追加。Codex の 6 件が通過した。

[Pi の設定不備](https://github.com/T4ko0522/keyveil/issues/9)と [Claude Code の開始通知](https://github.com/T4ko0522/keyveil/issues/10)でモデルが消える問題を修正。agent ・ CLI の 80 件、ロゴの 3 件、対象の Clippy が通過。

一時 HOME と Rust 製のローカル模擬 API を使い、Claude Code 2.1.353、OpenCode 2.6.4、Pi 1.10.0 の実 CLI からシェルツールを通して受付・終了履歴を確認。全てモデルは `claude-sonnet-4-6`、接続先はローカルのため不明。Pi の実行元は推定。OpenCode のプラグイン単独の寄与と外部サービスへの送信は未検証。

P05 ・ P06 の実 sudo 検証に着手。Keyveil の特権起動は無効。
