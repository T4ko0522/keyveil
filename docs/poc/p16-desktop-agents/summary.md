# P16 デスクトップ認証エージェント

systemd 259 の両スコープで応答、取消、期限切れと終了後の回収を確認した。本体のユーザー向け画面は隔離 Sway で、システム全体向けの応答権限は使い捨て VM で検証した。現行の[本体のエージェント](../../phase-6-desktop/desktop.md#systemd-password-agent)はシステム全体向けだけを扱う。実機でのディスク解除は未検証。[手順と実測](implementation.md)

Polkit は private D-Bus の模擬 Agent で cookie による取消、実 Authority で登録競合と別接続からの解除拒否を確認した。

使い捨て VM では、一般ユーザーごとに pkttyagent を登録し、実 Polkit の特権 helper と PAM を通じた本人認証と別ユーザーのパスワードの拒否を確認した。別の VM では本体の認証画面から失敗後に再認証できた。本体は専用バスで登録と認証元消失時の終了を確認した。

参照した契約は [systemd Password Agents](https://systemd.io/PASSWORD_AGENTS/) と [Polkit AuthenticationAgent](https://www.freedesktop.org/software/polkit/docs/latest/eggdbus-interface-org.freedesktop.PolicyKit1.AuthenticationAgent.html)。

GNOME Keyring は専用バスで登録競合・要求元照合・失効後の拒否を確認した。GCR 3.41.2 ・ 4.4.1 の複数モードで片側切断後も別要求を処理でき、隔離した GNOME Keyring 50.0 の作成・ロック・解除にも成功した。単一モードの待機再開には [#60](https://github.com/T4ko0522/keyveil/issues/60) が残る。

別の隔離 Sway 試験で両 GCR と実 UI を接続し、再入力と、模擬 logind のロック後の入力破棄を確認した。[終了異常 #76](https://github.com/T4ko0522/keyveil/issues/76)への修正後、GCR 3 の 15 会話と GCR 4 の 5 会話は正常終了した。実キーリングと実 UI を一続きにする経路、常駐時のプロセス管理、既存プロンプターへの切り替えは本 PoC の検証外。GCR 4 を使う[本体の結合試験](../../phase-11-desktop-auth/desktop-auth.md#本体の検証)は別に実施した。

[製品の待機要求の回帰試験](implementation.md#待機要求の昇格後の自動入力)では、入力先のフォーカス処理を遅らせると固定時間待機の自動入力が失敗した。フォーカス済みの描画を待つ変更後は、同じ遅延条件で 3 回連続の 9 要求が完了した。
