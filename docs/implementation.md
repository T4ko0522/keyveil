# 実装状況

| フェーズ | 状態 |
| --- | --- |
| [Phase 0　技術検証](phase-0-validation/README.md) | 部分検証 |
| [Phase 1　プロジェクト基盤](phase-1-foundation/README.md) | 基盤実装済み・ CI 並列化済み |
| [Phase 2　Rune UI](phase-2-overlay/README.md) | 入力補助・モニター設定・プレビューを実装、実機で部分検証 |
| [Phase 3　常駐処理とタッチ通知](phase-3-daemon/README.md) | ロック購読・状態配信・通知を実装、実機で部分検証 |
| [Phase 4　AI Sudo と実行履歴](phase-4-agent-sudo/README.md) | 起動保留・差分・変更計画・履歴集計を実装、実機で部分検証 |
| [Phase 5　Pinentry と SSH](phase-5-credentials/README.md) | 署名・復号・ SSH 接続を検証、切断時の入力破棄を実装 |
| [Phase 6　デスクトップ統合](phase-6-desktop/README.md) | 常駐処理と Git 署名を実機に適用、状態配信・ AskPass ・ Polkit ・ systemd のユーザー向けとシステム全体向けの認証を隔離環境で部分検証 |
| [Phase 7　対応環境の拡張](phase-7-compatibility/README.md) | リリース後の将来機能・部分検証済み |
| [Phase 8　セキュリティ強化](phase-8-security/README.md) | 認可移行の第 6 段階まで隔離環境で検証完了 |
| [Phase 9　認証 UI とタッチ通知](phase-9-auth-ux/README.md) | 実装完了、U2F ・ HMAC 通知は無効 |
| [Phase 10　AI エージェント統合](phase-10-agent-integration/README.md) | 4 種の実行前フックと登録・解除を実装、閉域で検証 |
| [Phase 11　デスクトップ認証の拡張](phase-11-desktop-auth/README.md) | GCR 4 用の連携を実装、隔離した実キーリングで検証。事前起動は見送り |
| [Phase 12　MCP と SSH 先の AI Sudo](phase-12-remote/README.md) | ローカル MCP と SSH 先の実行を実装、隔離 VM で検証 |
