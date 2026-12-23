# P16 デスクトップ認証エージェント

systemd 259 の per-user 実要求で応答、取消、期限切れ、先着回答と終了後の回収を確認した。Polkit は private D-Bus の模擬 Agent で cookie による取消、実 Authority で登録競合と別接続からの解除拒否を確認した。system-wide の実要求も専用 namespace の /run で応答・取消・期限切れ・回収を確認した。本体のユーザー向けエージェントで表示待ちの取消と次の要求への復帰を確認した。[手順と実測](implementation.md)

使い捨て VM では、一般ユーザーごとに pkttyagent を登録し、実 Polkit の特権 helper と PAM を通じた本人認証と別ユーザーのパスワードの拒否を確認した。この VM 試験は Keyveil の認証画面を経由していない。本体は専用バスで登録と認証元消失時の終了を確認した。

参照した契約は [systemd Password Agents](https://systemd.io/PASSWORD_AGENTS/) と [Polkit AuthenticationAgent](https://www.freedesktop.org/software/polkit/docs/latest/eggdbus-interface-org.freedesktop.PolicyKit1.AuthenticationAgent.html)。
