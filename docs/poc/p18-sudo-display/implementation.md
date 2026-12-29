# P18　Wayland への接続と提示

## 再現

x86_64 Linux、Nix Flakes、KVM を使う。ルートから次を実行する。2 番目のコマンドで[隔離 VM](../../../poc/agent/vm/display.nix) を起動する。

```sh
nix develop --command cargo build --locked -p keyveil-overlay --features rune-ui --example presentation
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test microvm dedicated_display_in_disposable_guest -- --ignored --nocapture
nix develop --command cargo test --locked -p keyveil-daemon --lib logind::
```

## システムサービスの Sway

NixOS 27.05（nixpkgs `1e69be9`）、Sway 1.12、2 vCPU、1536 MiB。ネットワーク、ホスト共有、永続ボリュームなし。systemd が一般ユーザーの Sway を PAM のログインセッション内で起動する。[試験ドライバー](../../../poc/agent/src/bin/microvm/display.rs) が専用 UID にランタイムディレクトリの通過と対象ソケットへの接続を ACL で許す。専用サービスでは実効 capability がなく、NoNewPrivileges が有効だった。

サービスで `ProtectHome=true` を指定するとソケットに到達できなかった。`read-only` に変更後、以下を含む 7 つの観測点をすべて通過した。

- [接続相手の UID ・ PID、systemd の MainPID、logind の照合](../../../crates/daemon/src/logind/display.rs)で、対象の Sway を受け入れ、同じ UID の別プロセスのソケットを拒否した。
- 接続済み FD を継承した[表示用の子プロセス](../../../crates/overlay/examples/presentation.rs)で、固定の模擬コマンドについて UI の表示可能状態と時刻付きの提示通知を確認した。画面のピクセルは検査していない。
- 子の正常終了後に監視が有効なことを確認し、同じセッションへのロック要求で失効した。ロック画面そのものは表示していない。

## 隔離 D-Bus での回帰試験

[通知の試験](../../../crates/daemon/src/logind/display/tests.rs) で初期照合中のロック、短いロックと解除、スリープ、主プロセス変更、監視切断による失効を確認した。別のログインへの通知が集中しても対象の照会が進み、無関係な通知が続いても定期照合は延期されなかった。`user-manager` ではログイン一覧の取得中にセッションの追加が通知されると、同じ制限時間内に一覧を取り直して重複を検出した。

## SDDM でのユーザー起動

上の表示サンプルに加えて本体の対象バイナリをビルドし、[NixOS モジュールを使う VM](../../../poc/agent/vm/user-display.nix) を起動する。

```sh
nix develop --command cargo build --locked -p keyveil-daemon --bin keyveild --bin keyveil-display-connect -p keyveil-cli --bin keyveil -p keyveil-credentials --bin keyveil-ai-askpass --bin keyveil-sudo-source
nix develop --command cargo test --locked -p keyveil-daemon --bin keyveil-display-connect
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test microvm -- --ignored --nocapture --test-threads=1 user_display_
```

NixOS 27.05、systemd 262.2。標準の `niri-session` で起動した Niri 26.04、Sway 1.12、Labwc 0.20.2 で、[本体の照合と AI Sudo](../../../poc/agent/src/bin/microvm/user_display.rs) の各 18 項目が通った。3 環境とも旧監視サービスは存在せず、コンポジター固有の IPC が未設定でも `keyveil doctor` が layer shell と時刻付きの表示通知を検出した。ロック画面の表示、Home Manager からの起動、パスワード入力は試験対象外。

- 自動設定で Niri は `user-manager`、Sway は `session` を使用した。Labwc は[実行ファイルと所属先](../../../prompts/distribution/nixos.md#ユーザー起動のコンポジター)を明示し、`session` を使用した。いずれも逆の所属先を指定すると拒否した。
- `keyveil-display-connect --check` は誤った `WAYLAND_DISPLAY` に依存しなかった。診断とブローカーの両方で、別の実行ファイルだけが待ち受ける場合、候補の重複、接続権限のない候補を拒否した。
- 元のソケット名を別プロセスが使用中に、正規のソケットを `wayland-42` に移した。本体の `keyveil sudo` と AI Sudo ブローカーでゲスト内の `id -u` が `0` を返した。このコマンドだけを `NOPASSWD` に設定した。
- 通常の sudo 用ブローカーと同じ引数・権限で試験プログラムを動かした。ログインユーザーから接続役の起動用ソケットと、表示用 UID から Wayland への直接接続は拒否された。表示用 UID は本体の `DisplaySession` 経由で時刻付きの提示を確認できた。
- 同じ操作の入力画面に使う別接続は、操作開始時と同じ相手なら照合に成功した。ロック後の古い操作では、新しい接続を使っても入力画面を許可しなかった。
- 短いロックと解除が続いた場合、コンポジター終了後に SDDM が再ログインした場合も、古い要求は失効し、新しい要求だけが通った。
