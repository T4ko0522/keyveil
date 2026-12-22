# P16 デスクトップ認証エージェント

部分検証。systemd 259 の per-user 実要求で応答、取消、期限切れ、先着回答と終了後の回収を確認した。Polkit は private D-Bus の模擬 Authority と Agent で登録競合と cookie による取消を確認した。[手順と実測](implementation.md)

Polkit の実 Authority、特権 helper、PAM、systemd の system-wide 要求への応答権限は未検証。実機への適用と本実装への組み込みは行っていない。

参照した契約は [systemd Password Agents](https://systemd.io/PASSWORD_AGENTS/) と [Polkit AuthenticationAgent](https://www.freedesktop.org/software/polkit/docs/latest/eggdbus-interface-org.freedesktop.PolicyKit1.AuthenticationAgent.html)。
