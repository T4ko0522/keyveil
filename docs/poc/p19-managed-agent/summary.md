# P19　管理下の gpg-agent と依頼元

隔離 VM で署名と復号の両方に、実行中の GPG が専用の状態出力へ通知する Pinentry の PID を使えることを確認した。Pinentry 側からも systemd の管理する agent の PID、実行ファイル、Assuan の両パイプを確認できた。

この識別には agent のソケットを専用 UID に制限し、GPG の起動と状態出力を同じサービスで管理する必要がある。`OPTION owner` は認可に使わない。試験用の Pinentry が固定の応答を返すため、入力画面、ロック時の失効、実カードはこの試験の範囲外。

[手順と観測結果](implementation.md)
