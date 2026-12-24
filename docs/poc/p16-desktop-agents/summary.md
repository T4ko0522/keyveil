# P16 デスクトップ認証エージェント

systemd 259 の両スコープで応答、取消、期限切れと終了後の回収を確認した。本体のユーザー向け画面は隔離 Sway で、システム全体向けの応答権限は使い捨て VM で検証した。実機でのディスク解除は未検証。[手順と実測](implementation.md)

Polkit は private D-Bus の模擬 Agent で cookie による取消、実 Authority で登録競合と別接続からの解除拒否を確認した。

使い捨て VM では、一般ユーザーごとに pkttyagent を登録し、実 Polkit の特権 helper と PAM を通じた本人認証と別ユーザーのパスワードの拒否を確認した。この VM 試験は Keyveil の認証画面を経由していない。本体は専用バスで登録と認証元消失時の終了を確認した。

参照した契約は [systemd Password Agents](https://systemd.io/PASSWORD_AGENTS/) と [Polkit AuthenticationAgent](https://www.freedesktop.org/software/polkit/docs/latest/eggdbus-interface-org.freedesktop.PolicyKit1.AuthenticationAgent.html)。
