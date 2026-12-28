# P18　Wayland への接続と提示

## 再現

x86_64 Linux、Nix Flakes、KVM を使う。ルートから次を実行する。2 番目のコマンドで[隔離 VM](../../../poc/agent/vm/display.nix) を起動する。

```sh
nix develop --command cargo build --locked -p keyveil-overlay --features rune-ui --example presentation
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test microvm dedicated_display_in_disposable_guest -- --ignored --nocapture
nix develop --command cargo test --locked -p keyveil-daemon --lib logind::
```

## 実測

NixOS 27.05（nixpkgs `1e69be9`）、Sway 1.12、2 vCPU、1536 MiB。ネットワーク、ホスト共有、永続ボリュームなし。systemd が一般ユーザーの Sway を PAM のログインセッション内で起動する。[試験ドライバー](../../../poc/agent/src/bin/microvm/display.rs) が専用 UID にランタイムディレクトリの通過と対象ソケットへの接続を ACL で許す。専用サービスでは実効 capability がなく、NoNewPrivileges が有効だった。

サービスで `ProtectHome=true` を指定するとソケットに到達できなかった。`read-only` に変更後、以下を含む 7 つの観測点をすべて通過した。

- [接続相手の UID ・ PID、systemd の MainPID、logind の照合](../../../crates/daemon/src/logind/display.rs)で、対象の Sway を受け入れ、同じ UID の別プロセスのソケットを拒否した。
- 接続済み FD を継承した[表示用の子プロセス](../../../crates/overlay/examples/presentation.rs)で、固定の模擬コマンドについて UI の表示可能状態と時刻付きの提示通知を確認した。画面のピクセルは検査していない。
- 子の正常終了後に監視が有効なことを確認し、同じセッションへのロック要求で失効した。ロック画面そのものは表示していない。

隔離 D-Bus では初期照合中のロック、短いロックと解除、スリープ、主プロセス変更、監視切断などを検証した。
