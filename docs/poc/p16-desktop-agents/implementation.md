# P16 デスクトップ認証エージェント

## 範囲と実行

実機設定を変更せず、systemd 259 の実コマンドと private D-Bus で検証する。

```sh
nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --offline
```

systemd と dbus-daemon が PATH に必要。試験コードは Rust のみ。一時ディレクトリと子プロセスは終了時に回収する。

## 実測

- systemd の `--user --no-tty` を権限 0700 の専用 `XDG_RUNTIME_DIR` で起動。要求先の `systemd/ask-password` は事前作成が必要だった。未作成時は要求せず失敗した。
- Unix datagram に `+fixture-value\0` を送り、続けて別の回答を送っても、実コマンドは最初の値だけを返した。要求ファイルとソケットは終了後に消えた。
- `-` による取消と 2 秒の期限切れで非成功終了し、標準出力は空だった。削除後のソケットへの遅延送信は失敗した。
- private D-Bus の模擬 [Authority](https://www.freedesktop.org/software/polkit/docs/latest/eggdbus-interface-org.freedesktop.PolicyKit1.Authority.html) に文字列のオブジェクトパスで登録し、重複登録の拒否と解除後の再登録を確認した。
- 模擬 Agent の実インターフェースへ BeginAuthentication を送り、異なる cookie の取消を拒否、同じ cookie の取消で `org.freedesktop.PolicyKit1.Error.Cancelled` を返した。

対象 3 試験が成功。systemd 2 試験は約 2 秒、Polkit 1 試験は約 20 ms。要求ソケットと実行時ディレクトリの所有 UID は一致した。

## 次の検証

Polkit の実 Authority による subject ・送信元の検証、既存 Agent との競合、PolkitAgentSession の特権 helper と PAM を隔離環境で確認する。systemd の system-wide 要求に対する権限取得も未検証。今回の成功から、これらの権限や認証の成功は判断できない。
