# Keyveil 開発ドキュメント

- [導入ガイド](../install.md) から環境別の設定と復旧手順をたどる。
- [製品仕様](../spec.md) で動作契約とリリース条件を確認する。
- [全体の実装状況](implementation.md) から各フェーズの進捗と作業内容をたどる。
- [PoC 一覧](poc/README.md) から検証手順と結果を確認する。
- [設計判断の記録](adr/) で、採用した方式とその理由を確認する。

[技術検証](phase-0-validation/README.md)を経て、製品仕様の段階 1〜4 をそれぞれ Phase 4〜7 で判定する。途中の実測には[認可サービスへの移行](adr/0004-broker-trust-boundary.md)前の結果も含む。現行の配布方法と環境別の検証結果は [Phase 7](phase-7-compatibility/compatibility.md) を参照する。

## 今後の実装計画

当面は既存の [Issue](https://github.com/T4ko0522/keyveil/issues) への対応を優先する。以下は実装計画に残す。

- [PIN の残り試行回数の保護](phase-5-credentials/credentials.md#pin-残り回数の接続調査)。対象のキー・ PIN 種別・要求に結び付いた最新の回数で、残り 2 回は警告し、1 回以下は入力を止める。説明文からは推測しない。
- [認証履歴](../spec.md#ログと実行履歴)。昇格要求に加え、Pinentry、AskPass、Polkit、systemd などの認証要求も受付から終了まで追跡する。入力内容は記録せず、回答の送信と認証結果を区別する。
- YubiKey 紛失時の代替認証。各認証元が許可する代替手段を利用者が選べるようにし、キーがない状態での復旧を検証する。取消や PIN 入力停止をきっかけに自動で別の経路へ切り替えない。
- [失敗時の効果音](phase-3-daemon/daemon.md#状態購読と設定)。既存の待機・抜き忘れ通知とは別に、対象とする失敗と通知方法を検討して採否を決める。

## 連携ごとの仕様と検証

| 調べたいこと | 関連文書 |
| --- | --- |
| 表示位置、入力、通知 | [オーバーレイ](phase-2-overlay/overlay.md)、[常駐処理](phase-3-daemon/daemon.md)、[タッチ通知の検証](phase-9-auth-ux/auth-ux.md#タッチ通知の検証) |
| AI Sudo と実行履歴 | [起動条件と認証方式](phase-4-agent-sudo/agent-sudo.md)、[実行元の判別](phase-4-agent-sudo/identity.md)、[実行前フック](phase-10-agent-integration/agents.md) |
| 表示先の照合と秘密入力の保護 | [認可サービスの導入と復旧](phase-7-compatibility/compatibility.md#認可サービスの導入と復旧)、[表示と実行の照合](phase-8-security/security.md#起動照合) |
| 署名、接続、デスクトップ認証 | [OpenPGP と SSH](phase-5-credentials/credentials.md)、[Home Manager と診断](phase-6-desktop/desktop.md)、[Polkit と Pinentry](phase-9-auth-ux/auth-ux.md)、[GNOME Keyring](phase-11-desktop-auth/desktop-auth.md) |
| 外部からの実行依頼 | [ローカル MCP と SSH 先の AI Sudo](phase-12-remote/remote.md) |
