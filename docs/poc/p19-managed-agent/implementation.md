# P19　依頼元の照合試験

x86_64 Linux、Nix Flakes、KVM の環境で次を実行する。

```sh
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test managed managed_gpg_origin_in_disposable_guest -- --ignored --nocapture
```

[隔離 VM](../../../poc/agent/vm/origin.nix)で systemd が専用 UID の `gpg-agent` にソケットを渡す。一般ユーザーの接続は権限エラーになった。[試験プログラム](../../../poc/agent/src/bin/managed/origin.rs)がゲスト内で一時鍵を作り、初回署名、再署名、設定の再読み込み後の復号を行う。

署名・復号の `PINENTRY_LAUNCHED` が試験用 Pinentry の PID と一致した。再署名は入力なしで成功した。起動引数だけで Pinentry を指定した試行では再読み込み後の復号が失敗したため、管理側の設定ファイルに固定した。
