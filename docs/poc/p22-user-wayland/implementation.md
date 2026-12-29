# P22　Wayland 表示先の検証

## 再現

x86_64 Linux、Nix Flakes、KVM を使う。リポジトリ直下で一般ユーザーとして実行する。

```sh
nix develop --command cargo build --locked -p keyveil-overlay --features rune-ui --example presentation
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --bin microvm -- wayland_login:: wayland_peer::
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test microvm -- --ignored --nocapture --test-threads=1 user_wayland_
```

## 比較条件

NixOS 27.05（nixpkgs `1e69be9`）、systemd 262.2、Niri 26.04、Sway 1.12。[隔離 VM の SDDM](../../../poc/agent/vm/sddm.nix) から標準のデスクトップエントリ（`niri-session`、`sway`）でログインし、[同じ試験](../../../poc/agent/src/bin/microvm/wayland.rs)を行う。[環境別の設定](../../../poc/agent/vm/wayland.nix)に起動するデスクトップ、許可する実行ファイルの実体、照合する所属先を指定する。

[接続処理](../../../poc/agent/src/bin/microvm/wayland_peer.rs)は要求ごとにログインユーザーの権限で起動し、そのユーザーのランタイムディレクトリにある番号付き Wayland ソケットを調べる。接続相手の UID と実行ファイルが一致する候補を 1 件に絞れた場合だけ、接続済み FD を表示用 UID に渡す。[実行ファイルの参照](https://man7.org/linux/man-pages/man5/proc_pid_exe.5.html)が許可されない環境では照合できない。

[表示側](../../../poc/agent/src/bin/microvm/wayland_login.rs)は取得前に logind の通知を購読し、接続相手の pidfd を [systemd の GetUnitByPIDFD](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.systemd1.html) に渡す。所属する unit を [logind](https://www.freedesktop.org/software/systemd/man/latest/org.freedesktop.login1.html) が示す前景セッションの `Scope` またはユーザーの `Service` と照合する。表示先を渡す直前に、元の接続とプロセスの生存、`seat0` の前景、ログイン状態、未処理の通知を再確認する。

## 検証記録

Rust の単体試験 5 件で候補の重複・照合不能・上限超過、指定した所属先の不一致、ロック状態の変更・無効化を拒否した。

Niri と Sway の両方で次を確認した。

- 接続役と表示役の Linux capability は空で、`NoNewPrivileges` が有効だった。表示役はユーザーのランタイムディレクトリを直接読めず、ログインユーザーは接続役の起動用ソケットを開けなかった。
- 同じ UID の別実行ファイルだけが待ち受ける場合、正規ソケットが複数の名前で見える場合、待ち受けを終了した候補が残る場合は FD を渡さなかった。
- 別のプロセスが元の名前を使用中でも、移動した正規ソケットを検出した。指定と異なる所属先では拒否し、指定どおりなら[表示サンプル](../../../crates/overlay/examples/presentation.rs)で時刻付きの提示を確認した。
- `loginctl lock-session` で失効し、解除後も元の要求は復活しなかった。照合の合間にロック・解除した場合も、受信済みの通知によって失効した。
- 試験用の D-Bus 接続を閉じると再照合に失敗し、新規要求に成功しても元の要求には表示 FD を渡せなかった。
- コンポジター終了後、SDDM の再ログインで PID とセッション ID が変わり、新しい要求だけが通った。

実際のロック画面、複数座席での同時ログイン、利用者の同意、秘密入力、昇格は検証していない。
