# Keyveil 開発ドキュメント

- [製品仕様](../spec.md) で動作契約とリリース条件を確認する。
- [全体の実装状況](implementation.md) から各フェーズの進捗と作業内容をたどる。
- [PoC 一覧](poc/README.md) から検証手順と結果を確認する。
- [判断待ちの記録](adr/) はユーザー判断で作業を止めた場合に作成する。

開始順は [Phase 0](phase-0-validation/README.md) を参照する。仕様の段階 1〜4 はそれぞれ Phase 4〜7 で判定する。[Phase 7 の対応環境の拡張](phase-7-compatibility/compatibility.md)は初回リリース後に進める。

## 今後の実装計画

当面は既存の [Issue](https://github.com/T4ko0522/keyveil/issues) への対応を優先する。以下は実装計画に残す。

- [PIN の残り試行回数の保護](phase-5-credentials/credentials.md#pin-残り回数の接続調査)。対象のキー・ PIN 種別・要求に結び付いた最新の回数で、残り 2 回は警告し、1 回以下は入力を止める。説明文からは推測しない。
- [認証履歴](../spec.md#ログと実行履歴)。昇格要求に加え、Pinentry、AskPass、Polkit、systemd などの認証要求も受付から終了まで追跡する。入力内容は記録せず、回答の送信と認証結果を区別する。
- YubiKey 紛失時の代替認証。AI Sudo のパスワード入力を含め、各認証元が許可する代替手段を利用者が選べるようにし、キーがない状態での復旧を検証する。取消や PIN 入力停止をきっかけに自動で別の経路へ切り替えない。
- [失敗時の効果音](phase-3-daemon/daemon.md#状態購読と設定)。既存の待機・抜き忘れ通知とは別に、対象とする失敗と通知方法を検討して採否を決める。

## 追加の実装計画

Phase 8 で秘密入力と起動条件を検証し、以降の連携にも同じ条件を適用する。P0 を最優先とし、コストは検証を含む相対的な見積もりとする。各項目に完了条件と参考にした OSS の実装を示す。

| Phase | 優先度 | 作業項目 | コスト |
| --- | --- | --- | --- |
| 8 | P0 | [秘密入力プロセスのメモリ保護](phase-8-security/security.md#秘密入力の保護) | 小 |
| 8 | P0 | [コマンド表示と実行の同一性](phase-8-security/security.md#表示と実行の同一性) | 中 |
| 8 | P0 | [認証・実行状態の形式検証](phase-8-security/security.md#認証と実行の形式検証) | 中〜大 |
| 9 | P1 | [Polkit の認証会話](phase-9-auth-ux/auth-ux.md#polkit-の認証会話) | 中 |
| 9 | P1 | [Pinentry の再入力と情報表示](phase-9-auth-ux/auth-ux.md#pinentry-の再入力と情報表示) | 小〜中 |
| 9 | P1 | [U2F ・ HMAC のタッチ通知](phase-9-auth-ux/auth-ux.md#タッチ通知の検証) | 小〜中 |
| 10 | P1 | [PreToolUse フック](phase-10-agent-integration/agents.md#実行前フック) | 中 |
| 10 | P1 | [エージェント連携の自動セットアップ](phase-10-agent-integration/agents.md#連携のセットアップ) | 中 |
| 11 | P1 | [GNOME Keyring 連携](phase-11-desktop-auth/desktop-auth.md#gnome-keyring) | 中〜大 |
| 11 | P2 | [認証 UI の事前起動の評価](phase-11-desktop-auth/desktop-auth.md#事前起動の評価) | 中 |
| 12 | P2 | [MCP サーバー](phase-12-remote/remote.md#mcp-サーバー) | 中 |
| 12 | P2 | [SSH 先の AI Sudo 承認](phase-12-remote/remote.md#ssh-先での実行) | 大 |
