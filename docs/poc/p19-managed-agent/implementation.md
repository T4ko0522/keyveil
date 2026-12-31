# P19　依頼元の照合試験

x86_64 Linux、Nix Flakes、KVM の環境で次を実行する。

```sh
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test managed managed_gpg_origin_in_disposable_guest -- --ignored --nocapture
```

[隔離 VM](../../../poc/agent/vm/origin.nix)で systemd が専用 UID の `gpg-agent` にソケットを渡す。一般ユーザーの接続は権限エラーになった。[試験プログラム](../../../poc/agent/src/bin/managed/origin.rs)がゲスト内で一時鍵を作り、初回署名、再署名、設定の再読み込み後の復号を行う。

署名・復号の `PINENTRY_LAUNCHED` が試験用 Pinentry の PID と一致した。再署名は入力なしで成功した。起動引数だけで Pinentry を指定した試行では再読み込み後の復号が失敗したため、管理側の設定ファイルに固定した。

## 本体との統合

```sh
nix develop --command cargo build --locked -p keyveil-cli --bin keyveil -p keyveil-daemon --bin keyveild -p keyveil-credentials --bin keyveil-gpg --bin keyveil-pinentry --bin keyveil-credential-broker
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test managed managed_pinentry_in_disposable_guest -- --ignored --nocapture
```

[本体の NixOS モジュールを使う VM](../../../poc/agent/vm/managed.nix)で署名と復号に別々の試験鍵を使用した。デスクトップには公開鍵と暗号文だけを渡した。Sway 上の入力画面で Esc、クライアント停止、セッションのロックでは署名が返らず、解除後の新規要求は成功した。再署名は入力なしで成功し、Git の署名コミットを検証できた。復号は改めて入力し、元の平文と一致した。

実際の GPG の署名中に検出器の待機開始と終了を模擬した。待機終了だけでは署名も完了通知も出なかった。入力ストリームを閉じると署名が作られ、検証できた。

## PC/SC の接続制限

[PC/SC #119](https://github.com/T4ko0522/keyveil/issues/119#issuecomment-8227858382) の検証では、[pcsc-lite 2.5.3](https://github.com/LudovicRousseau/PCSC/blob/2.5.3/src/auth.c#L114-L136) の照会で [Polkit 128](https://github.com/polkit-org/polkit/blob/128/src/polkitbackend/polkitbackendduktapeauthority.c#L464-L503) がサービス名と `NoNewPrivileges` を取得できず、両方を条件にしたルールではエージェントの接続も拒否された。

上の統合試験では [PC/SC の接続処理](../../../poc/agent/vm/pcsc.rs)をエージェントと同じ UID の鍵準備サービスからも実行した。エージェントは接続に成功し、鍵準備サービスでは通常の接続と中継ソケットへの直接接続がともに拒否された。

別の隔離 VM で [opcard-rs 1.11.0](https://github.com/Nitrokey/opcard-rs/blob/v1.11.0/examples/vpicc.rs) を vsmartcard-vpcd 0.10 に接続した。使い捨ての Ed25519 署名用サブキーを `oct` 0.11.16 で仮想カードに登録し、NixOS の `openpgp.publicKeys` で対応する公開鍵を専用ホームに渡した。署名の検証用に利用者側の鍵リングにも公開鍵を登録した。

GnuPG 2.4.9 でカードを手動照会せず、署名用サブキーのフィンガープリントを指定して `git commit -S` を実行した。Keyveil の PIN 入力を取り消すとコミットは作成されなかった。再試行で署名が完了し、`git verify-commit HEAD` が成功した。`git show -s --format=%GF HEAD` は指定したフィンガープリントと一致した。
