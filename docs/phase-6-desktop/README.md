# Phase 6　デスクトップ統合

Home Manager に `inputs.keyveil.homeManagerModules.default` を読み込み、`services.keyveil.enable = true;` を設定すると、Git の OpenPGP 署名、Pinentry、SSH AskPass、常駐処理が有効になる。署名鍵と自動署名の設定は維持する。

最小構成と既存の Git・GPG 設定を併用した構成で出力を確認した。実機への適用と署名確認は未実施。

追加機能の仕様と検証項目を各フェーズに反映した。状態連携は常駐処理の公開項目を確定してから接続する。

- [作業項目と完了条件](desktop.md)
- [関連する製品仕様](../../keyveil-spec.md)

## 追加機能の実装計画

- [Phase 2 表示・操作と秘密入力の補助](../phase-2-overlay/overlay.md#追加の実装計画)
- [Phase 3 状態購読・抜き忘れ通知・設定管理](../phase-3-daemon/daemon.md#追加の実装計画)
- [Phase 4 AI Sudo ・実行前プレビュー・履歴集計](../phase-4-agent-sudo/agent-sudo.md#追加の実装計画)
- [Phase 6 デスクトップ連携と診断](desktop.md#状態連携と操作支援)
