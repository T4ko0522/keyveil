# P17　NixOS の認可境界の検証手順

## 再現

x86_64 Linux、Nix Flakes、利用可能な KVM が必要。リポジトリのルートで次を実行する。2 つ目のコマンドで隔離 VM を構築・起動する。

```sh
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-broker-poc --lib --bins --test vm
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-broker-poc --test vm -- --ignored --nocapture
nix develop --command cargo clippy --locked --manifest-path poc/Cargo.toml -p keyveil-broker-poc --all-targets -- -D warnings
```

## 構成

[ゲスト定義](../../../poc/broker/vm/default.nix)はルートの Flake と [共通の microvm.nix](../../../poc/microvm.nix) を使う。検証時は NixOS 27.05（nixpkgs `1e69be9`）、Rust 1.99.1、QEMU、1 vCPU、768 MiB。外部ネットワーク、ホスト共有、永続ボリュームはない。

systemd が broker、表示、実行、入力応答、セッション監視の各役割を別々の非特権 UID で起動する。通常の依頼元は同じ UID の 2 プロセスを使う。各プロセスは実効 capability が空で、`NoNewPrivileges` が有効なことを確認してから処理を始める。

[試験ドライバー](../../../poc/broker/src/fixture.rs)は専用アカウントから各役割に模擬操作を指示する。[broker](../../../poc/broker/src/service.rs) は公開用と専用グループ用のソケットを分け、接続時の `SO_PEERCRED` と接続ごとの番号から役割と所有者を決める。[許可状態](../../../poc/broker/src/lib.rs)はメモリ内に同時に 1 件だけ保持する。期限は試験用の 3 秒で、製品のカウントダウンとは独立している。

## 実測

| 試験 | 観測結果 |
| --- | --- |
| 同一 UID | 2 プロセスが専用ソケットへの接続を権限エラーで拒否された。公開側からの表示確認・許可消費・別接続の取消は拒否され、依頼元の取消は通った |
| 模擬起動 | 表示前、内容違い、受取先違い、再利用を拒否した。提示した要求を指定の実行接続だけが 1 回消費できた |
| 模擬入力 | 同じアダプター用 UID の別接続でも消費できなかった。ロック・期限切れ・元の接続の切断後は旧要求を拒否した |
| 失効 | 取消、ロック後の解除、期限切れ、依頼元・表示元・実行先・監視元の切断後は起動許可を消費できなかった |
| 再起動 | 許可確定後にゲスト内で systemd が broker を再起動した。接続先の PID 変更と初期ロックを確認し、解除後も旧要求は拒否され、新規要求は通った |

単体試験で broker 再生成後に連番と内容が一致すると古い確認が受理された。要求 ID を OS の乱数で毎回生成するよう変更し、同じ内容で再試験した。ID を知っていても所有者と受取先の照合は省略されない。

[ホスト側の試験](../../../poc/broker/tests/vm.rs)は起動から完了までの 7 種類の結果を必須とする。起動だけで電源を切った段階では失敗した。最終版はホスト側の 7 件と Clippy が成功し、隔離 VM を 2 回起動して両方で全項目が通った。
