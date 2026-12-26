# P07　YubiKey タッチ検出

実機で試験プログラム自身の FIDO 2.1 選択要求とタッチ応答を確認した。通常の sudo でも pam-u2f の待機中に通知が表示され、終了後に消えた。ファイルの開閉だけでは要求元や認証結果を特定できない。

YubiKey 5C NFC で OpenPGP 署名と ssh-agent 経由の SSH 署名の待機表示・消去を確認した。OpenPGP は外部検出器による推定、SSH は OpenSSH の案内に基づく。通知の終了だけではタッチの成否を判断できない。FIDO 2.1 の選択成功後はチェック表示を実機で確認した。[検証記録](implementation.md)

[yubikey-touch-detector 1.15.0](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/notifier/message.go#L10-L18) は、[U2F と FIDO2 の待機](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/detector/u2f_linux.go#L224-L259)を同じ信号で通知する。WebAuthn ・パスキーを除外できない。[HMAC](https://github.com/max-baz/yubikey-touch-detector/blob/0f1b3e3a8ae1b9eba01a049974ed73c633902d5a/detector/hmac_linux.go#L38-L73) は同じ機器の hidraw の一部が消失したことから待機を推定する。対象アプリでの待機と抜き差し時の誤通知は未検証。どちらも通知を無効に保ち、終了からタッチ成功を推定しない。
