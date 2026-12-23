# P07　YubiKey タッチ検出

実機で試験プログラム自身の FIDO 2.1 選択要求とタッチ応答を確認した。通常の sudo でも pam-u2f の待機中に通知が表示され、終了後に消えた。ファイルの開閉だけでは要求元や認証結果を特定できない。

YubiKey 5C NFC で OpenPGP 署名と ssh-agent 経由の SSH 署名の待機表示・消去を確認した。OpenPGP は外部検出器による推定、SSH は OpenSSH の案内に基づく。通知の終了だけではタッチの成否を判断できない。FIDO 2.1 の選択成功後はチェック表示を実機で確認した。[検証記録](implementation.md)
