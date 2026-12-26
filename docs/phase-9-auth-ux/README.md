# Phase 9　認証 UI とタッチ通知

Pinentry の [案内後に残る試行回数 #74](https://github.com/T4ko0522/keyveil/issues/74) を修正。案内の原文は表示し、通常終了と取消のどちらでも次の入力には回数を引き継がない。模擬会話 16 件が成功。

[Polkit の表示権確認とフォーカスの競合 #65](https://github.com/T4ko0522/keyveil/issues/65) を修正。フォーカスを一度だけ通知し、同時に届いた表示権確認にも応答する。失効時を含む 4 件が成功。

[Polkit ・ Pinentry とタッチ通知](auth-ux.md)の実装を完了。隔離した Sway で再入力・ロック後の再要求、専用バスで検出器の混在信号と切断を確認した。

U2F は WebAuthn と識別できず、HMAC は実機未検証のため、両方の通知を無効に保つ。HMAC の公開前に [P07 の手順](../poc/p07-touch/implementation.md#実機での観測手順)で対象アプリの待機と機器の抜き差しを確認する。
