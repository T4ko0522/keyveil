# 対応環境の拡張

- [ ] Hyprland、Sway、NixOS 以外の環境で同じ操作を確認する。
- [ ] WebAuthn の検出範囲を追加環境で再検証し、他社製キー、PIV、PKCS#11、age、VPN、KeePassXC、OTP を経路ごとに評価する。

## 完了条件

仕様の段階 4 に従い、確認できた機能と制約を環境別に公開する。

## 外部依存の分離計画

1. P0 配布元に署名と AskPass の実装を揃える。管理操作の実行パスをビルド時に確定し、ホストの PAM 設定を読み取り専用で診断する。
2. P1 診断を表示・認証・常駐環境に広げる。配布用 unit と描画資源を一元管理し、Git 署名・ Pinentry ・ SSH を個別に選択できるようにする。
3. P2 systemd と logind の呼び出しを集約し、コンポジターごとの差を分離する。一般 Linux の標準配置と各 IPC の応答を検証する。

実機での切り替えは [移行判断](../adr/0002-host-integration.md) に従う。

## 配布とホストの分担

NixOS は `.#default`、通常の Linux 配置で Nix を使う場合は `.#linux` を選ぶ。Home Manager の `targets.genericLinux.enable` が有効なら `.#linux` が選ばれる。明示的に選ぶ場合は `services.keyveil.package = inputs.keyveil.packages.${pkgs.stdenv.hostPlatform.system}.linux;` を指定する。どちらも描画用ライブラリとフォントを配布し、ホストの sudo と管理対象コマンドの位置をビルド時に固定する。Nix を使わず Cargo でビルドする場合、これらの既定位置は `/usr/bin`。

[Home Manager を使わない導入手順](../phase-6-desktop/desktop.md#home-manager-を使わない場合)と[診断方法](../phase-6-desktop/desktop.md#診断)を参照。

## 検証範囲

| 対象 | 確認した範囲 |
| --- | --- |
| Git Flake | 資格情報の入力 7 件のうち 3 件が未追跡で欠落。追加予定に登録後は全件を認識 |
| Home Manager | 一般 Linux と NixOS のパッケージ選択、個別連携、配布版 unit の参照を評価。ホストには未適用 |
| Debian Bookworm | Nix のないコンテナでコマンド配置、実行前プレビュー、CLI、診断、デーモンの対象 50 件と隔離 D-Bus でのセッション試験が成功。実機 D-Bus 用 2 件は対象外 |
| Niri | 実セッションで出力・全画面状態、配列、layer shell、presentation を照会 |
| Sway | 隔離した Sway 1.12 で [SSH AskPass のフォーカス・失効・クリップボード](../poc/p10-secret-input/implementation.md#実-cli-からのフォーカス要求と失効)を検証 |
| Hyprland | [KWin 上の仮想セッション](../poc/p15-compatibility/summary.md)で出力切替、全画面、入力、SSH AskPass を検証。同一座標での再クリックに制約あり。実機未確認 |
| logind | [隔離 D-Bus での失効・拒否](../poc/p12-session-lock/implementation.md#logind-の直接照会)を確認 |

## 機能ごとに残る依存

| 機能 | 必要なものと使えない場合の動作 |
| --- | --- |
| 常駐と表示権 | 同一ユーザーの Unix ソケットと絶対パスの `XDG_RUNTIME_DIR` を使う。デーモンに対象の `XDG_SESSION_ID` が渡らない場合、または system bus で logind の状態を取得できない場合は要求を拒否する |
| 表示と入力 | Wayland、layer shell、libwayland-client、libxkbcommon、フォントが必要。出力の追従・全画面判定・配列表示はコンポジターの IPC を使う。全画面時に隠す設定では状態不明でも隠す。Fcitx5 の入力方式とデスクトップ通知はセッションバスを使う |
| AI Sudo | 時刻付きの表示確認、systemd ユーザーマネージャー、cgroup v2、procfs、制御端末、sudo が必要。PAM とキー登録はホストで管理する。認証拒否の判別とログ閲覧には journal の参照権限も必要 |
| タッチと装置 | 待機通知は設定したファイルと inotify、Yubico 製品の接続検出は USB の sysfs に依存する。機器の存在だけではタッチを確定しない |
| 署名・接続 | Git、GnuPG とエージェント、OpenSSH の実行環境と各設定を使う。Git のローカル指定はユーザー設定より優先される |
| 実行元と差分 | procfs の祖先プロセスとハーネス別の設定・フックを参照する。`/nix/store` の照合は Nix ラッパーの識別に限る。識別できない場合は前回の引数を表示しない |

配布版の Claude フックは同じパッケージの CLI を直接呼ぶ。ソースの設定をそのまま使う場合だけ、CLI を PATH から解決する。

開発シェルは検証用に dbus-daemon、systemd-analyze、xkbcli、unshare を提供する。隔離画面での検証には、対象に応じて Sway、foot、grim、wl-clipboard、Niri、Xvfb などを別途用意する。
