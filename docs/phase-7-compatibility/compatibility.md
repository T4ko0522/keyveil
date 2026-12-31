# 対応環境の拡張

[検証範囲](#検証範囲)には配布物と実行環境の組み合わせを、[経路別評価](#追加候補の経路別評価)には連携ごとの実測と未確認の操作を記す。

## 完了条件

- キー未接続で、一般の `sudo -A` のパスワードと GPG ・ SSH のパスフレーズを入力・取消できる。
- YubiKey 5 で、PIN 入力とタッチ待ちを区別し、接続・取り外しを確認できる。

仕様の段階 4 に従い、確認できた機能と制約を環境別に公開する。

## 配布とホストの分担

NixOS は `.#default`、通常の Linux 配置で Nix を使う場合は `.#linux` を選ぶ。Home Manager の `targets.genericLinux.enable` が有効なら `.#linux` が選ばれる。明示的に選ぶ場合は `services.keyveil.package = inputs.keyveil.packages.${pkgs.stdenv.hostPlatform.system}.linux;` を指定する。どちらも描画用ライブラリとフォントを配布し、ホストの sudo と管理対象コマンドの位置をビルド時に固定する。通常の Linux 向けに Cargo でビルドする場合、ホストコマンドの既定位置は `/usr/bin`、AI Sudo の入力ヘルパーは `/opt/keyveil/bin/keyveil-ai-askpass`。PAM と鍵の管理はホスト側で行う。既存の常駐処理や署名設定からの切り替えは [移行判断](../adr/0002-host-integration.md) を参照する。

### 認可サービスの導入と復旧

| 配布 | 導入条件と切り戻し |
| --- | --- |
| NixOS | [システム側で対象の認可サービスを設定](../../prompts/distribution/nixos.md#認可サービスの設定)し、Home Manager で利用するクライアントを選ぶ。戻すときは処理を終了し、ユーザー設定を先に戻してからシステム側の許可を撤回する |
| 一般 Linux のユーザーサービス | [常駐処理](../phase-6-desktop/desktop.md#home-manager-を使わない場合)だけでは認可サービスは導入されない。撤去時は以前の unit を復元してユーザーマネージャーを再読み込みする |
| 一般 Linux の AppImage | [認可サービスの設定](../../prompts/distribution/appimage.md#認可サービスの設定)に従い、`services plan` で対象を確認し、管理者が `services install` で導入する。更新・撤去時は連携を戻して `services uninstall` を実行する。専用アカウントと鍵は残る |

[診断](../phase-6-desktop/desktop.md#診断)で対象の認可先を確認する。認可サービスや信頼できる表示先がない場合、AI Sudo、通常の sudo の AskPass、管理下の OpenPGP、SSH、Git HTTPS は拒否する。既存の端末入力やデスクトップの agent はそのまま使える。

### ユーザー起動の表示先を配布する場合

[接続役](../../crates/daemon/src/bin/keyveil-display-connect.rs)は root 管理の `/etc/keyveil/compositor.json` から実行ファイルの絶対パス、所属先、検証条件を読み込む。配布側は同じ `placement` からブローカーの引数 `user/session` または `user/user-manager` を生成する。設定の省略や不明な検証条件は拒否する。

一般 Linux で、前景セッションの scope に所属する `/usr/bin/sway` を指定する例。

```json
{"executable":"/usr/bin/sway","placement":"session","trust":"root-managed"}
```

どの配布でも実行ファイルと経路全体の[所有者・権限](../../crates/core/src/executable.rs)を検証する。[NixOS モジュール](../../nix/user-display.nix)は `trust` に `{"read-only-under":"/nix/store"}` を指定し、リンク解決後の実体がストア内にあり、書き込み権限がないことも要求する。[AppImage のインストーラー](../../prompts/distribution/appimage.md#ユーザー起動のコンポジター)は `user_compositor` から `root-managed` の設定と各ブローカー専用の接続ソケットを生成する。接続役は要求ごとに対象のデスクトップ UID で起動する。

### AppImage の作成

[パッケージ処理](../../nix/appimage.nix)には、同じ CPU 向けの通常の Linux バイナリと `target/release/plugins` 以下の SSH ・ age ・ PKCS#11 が必要。Nix 用の実行ファイルは使えない。

1. [ワークフローのビルド手順](../../.github/workflows/appimage.yml)に従い、Flake が固定した age-plugin-yubikey、yubico-piv-tool、OpenSC のソースをビルド環境内の `/sources/age`、`/sources/piv`、`/sources/opensc` に用意する。
2. Debian 12 のビルド環境で依存パッケージを導入し、リポジトリのルートから [`bash packaging/appimage/plugins.sh`](../../packaging/appimage/plugins.sh) を実行する。同じ環境で `cargo build --locked --release --bins -p keyveil-cli -p keyveil-daemon -p keyveil-credentials -p keyveil-distribution` を実行する。
3. 成果物を共有する Nix 環境で `nix run .#appimage -- target/release` を実行する。作業ディレクトリに AppImage と SHA-256 ファイルを出力する。

[配布用ワークフロー](../../.github/workflows/appimage.yml)は手動実行または `v*` タグで Debian 12 上の x86_64 版をビルドし、展開実行を検証し、FUSE を利用できるランナーでは通常起動も試して成果物を保存する。`v*` タグの push 時のみ、同じタグの GitHub Release を作成し、AppImage と SHA-256 ファイルを添付する。既存の Release では同名のファイルを上書きし、下書きなら公開する。[導入と復旧](../../prompts/distribution/appimage.md)を参照。

## 検証範囲

以下のユーザー起動と AI Sudo のパスワード入力の検証結果は、[AppImage の公開タグ `v0.1.0` と `v0.1.1`](../../prompts/distribution/appimage.md#認可サービスの設定) には適用できない。

[AppImage の実セッション試験](../../crates/distribution/tests/user_display_guest.rs)はネットワークを切った Debian 13 の KVM（x86_64、Linux 6.12、systemd 257.13、Sway 1.10.1）で実施した。Debian 12 向けのローカルビルドを展開実行し、greetd から UID 1000 でログインした。通常起動の `session` と `systemd-run --user --scope` による `user-manager` の両方で、出力したユーザー unit から常駐を開始し、`sudo -A` と AI Sudo でゲストの PAM パスワード認証後に `id -u` が `0` を返した。Esc による取消、所属先と実行ファイルの不一致の拒否、変更済み設定の保護、復元後の撤去も確認した。

AI Sudo の起動元照合は、CLI と常駐プロセスのユーザー名前空間が異なる場合に拒否された。[systemd のユーザーサービス](https://www.freedesktop.org/software/systemd/man/257/systemd.exec.html#ProtectHome=)でファイルシステム隔離を有効にすると、`PrivateUsers=no` を指定しても別の名前空間になった。[管理者が導入した AI Sudo 用の unit](../../prompts/distribution/appimage.md#計画の確認と導入)ではこの隔離を使わない。

追加試験では AI Sudo 単独でも認証と取消を確認した。通常の sudo 単独ではユーザー配置の AppImage で常駐し、CLI の FUSE 起動と展開実行の両方で認証と取消を確認した。展開実行を繰り返すとシンボリックリンク作成の警告が出た。FUSE 起動では発生しなかった。

再実行時は `rustc --edition 2024 --test` で上記の試験をビルドし、使い捨ての Debian VM の `/usr/local/bin` に実行ファイルを、`/root/Keyveil.AppImage` に検証用の配布物を配置する。未使用の UID 1000、greetd、Sway、wtype、仮想 GPU とキーボードが必要。カーネル引数に `keyveil.disposable=user-display` を指定し、ゲスト内で root として試験を `--ignored --nocapture` 付きで実行する。もう 1 台の新規ゲストでは `keyveil.placement=user-manager` を追加する。試験はゲストのログイン設定と sudoers を変更する。

AppImage の `services plan` は Debian 12、Ubuntu 24.04、Fedora、Arch Linux のコンテナで確認した。Debian 12 と 13 の [隔離 VM 試験](../../crates/distribution/tests/services_guest.rs)では、AI Sudo 単独、`sudo -A` 単独、全 5 経路で導入と撤去を確認した。途中失敗時の復旧と再導入に成功し、表示先不在での OpenPGP 操作、別 UID への鍵保管先の引き継ぎ、変更済みの設定の削除は拒否した。Debian 13 ではユーザー起動用の全 5 経路の接続ソケットについて、各ブローカー専用の所有者と権限、撤去後の消失も確認した。

[ADR 0004](../adr/0004-broker-trust-boundary.md) の配布回帰では、Debian 12 で作成した x86_64 のリリース用バイナリと AppImage を Debian 12、Ubuntu 24.04.5、Fedora 45、Arch Linux の隔離環境で検証した。ネットワークとホストのサービスを切り離し、5 経路の認可先の不在、起動・応答の拒否、設定の出力と復元を[共通の Rust 試験](../../crates/distribution/tests/support/standalone.rs)で確認した。AppImage は SHA-256 を照合し、展開実行で固定リンクの追加と撤去も確認した。

Nix の `.#default` と `.#linux` でも同じ拒否・復元試験に成功した。[NixOS の隔離 VM](../../poc/agent/src/bin/managed/distribution.rs)で、パッケージだけの構成から 5 経路を有効化し、対象ユーザー専用のソケットと表示先不在時の拒否を確認した。元の構成へ戻すと公開・内部ソケットと接続先設定がなくなり、GPG と SSH の agent が停止した。sudo の PAM 設定は変わらず、鍵の保管先に置いたテストファイルも残った。FUSE を有効にした同じ VM で AppImage を通常起動できた。

同じ NixOS パッケージで [nh の構成切り替え](../poc/p05-sudo-lifecycle/implementation.md#nh-による構成の切り替え)と [Pinentry、SSH、sudo、Git HTTPS の正規操作・拒否](../../poc/agent/tests/managed.rs)も再検証した。秘密入力と PAM はゲスト内の試験用データで、カードのタッチは模擬した。

以下は環境別の補足記録。Pinentry と AskPass の直接起動は認可移行前の試験。

| 対象 | 確認した範囲 |
| --- | --- |
| Git Flake | 認証用の実行ファイルと関連モジュールのソース一式の収録、起動元のプログラムと nh プラグインの指定を確認 |
| Home Manager | 一般 Linux と NixOS のパッケージ選択、個別連携、配布版 unit の参照を評価。ホストには未適用 |
| AppImage（x86_64） | [CI で FUSE 起動](https://github.com/T4ko0522/keyveil/actions/runs/51330341440)を確認。Debian 12 ・ Ubuntu 24.04.5 ・ Fedora 45 ・ Arch Linux のコンテナで展開実行し、CLI、Pinentry、固定リンク、Polkit ・ systemd への振り分けを確認。これらのコンテナでは実セッションの常駐と認証は未検証 |
| Debian Bookworm | Nix のないコンテナでコマンド配置、実行前プレビュー、CLI、診断、デーモンの対象 50 件と隔離 D-Bus でのセッション試験が成功。実機 D-Bus 用 2 件は対象外 |
| Niri | 実セッションで出力・全画面状態、配列、layer shell、presentation を照会 |
| Sway | 隔離した Sway 1.12 で [SSH AskPass のフォーカス・失効・クリップボード](../poc/p10-secret-input/implementation.md#実-cli-からのフォーカス要求と失効)を検証 |
| Hyprland | [KWin 上の仮想セッション](../poc/p15-compatibility/summary.md)で出力切替、全画面、入力、SSH AskPass の再クリックを検証。実機未確認 |
| logind | [隔離 D-Bus での失効・拒否](../poc/p12-session-lock/implementation.md#logind-の直接照会)を確認 |

### NixOS と Home Manager の設定

[Home Manager の生成設定](../../crates/distribution/tests/home_manager.rs)を Git で読み、OpenPGP のみ、SSH のみ、両方、どちらも使わない場合に、未選択の署名コマンドと署名形式・鍵・自動署名設定が変わらないことを確認した。Polkit、GNOME Keyring、systemd のエージェントは単独・同時の 4 構成で `systemd-analyze --user verify` を実行し、修正前に発生した起動順の循環が解消した。

[公開鍵の登録](../../crates/distribution/tests/nixos_module.rs)は一時鍵で再実行、更新、既存鍵の保持、秘密鍵の拒否を確認した。NixOS の隔離 VM で公開鍵を更新して構成を切り替えると、次のエージェント起動時に同じ鍵へ新しいユーザー ID が追加された。公開鍵の指定と [PC/SC](../poc/p19-managed-agent/implementation.md#pcsc-の接続制限) を外すと、中継ソケットと追加の Polkit ルールは消え、登録済みの鍵は残った。

### Nix のプラグイン同梱と依存

x86_64-linux で [同梱構成](../../plugin/README.md#nix-で同梱するプラグインを選ぶ)だけを変えて NixOS 版をビルドし、`nix path-info --closure-size` で実行時依存を含むサイズを測定した。

| 同梱 | ストアパス数 | 合計 | 標準版からの削減 |
| --- | ---: | ---: | ---: |
| 標準の 4 種 | 159 | 1,829 MiB | — |
| age、nh | 155 | 1,700 MiB | 7.0% |
| なし | 114 | 1,360 MiB | 25.6% |

age と nh に絞ると OpenSC と yubico-piv-tool が外れた。OpenSSH は本体の署名にも使うため残る。各構成で有効化・再適用・解除を確認した。未同梱の項目を有効にすると `keyveil plugins apply` は対象名を返して失敗し、既存のリンクは残った。

NixOS 版の 16 通りと一般 Linux 版の 8 通りを x86_64-linux と aarch64-linux で評価した。全 48 構成で選択したプラグインの依存を確認し、指定順を逆にしても同じビルド定義になった。同梱内容が異なる場合は本体のビルド結果も別になる。CI の配布対象は増やさず、[回帰試験](../../crates/distribution/tests/distribution.rs)では代表的な組み合わせを評価する。

### 認可移行の再検証

KVM を使える x86_64 Linux で次の試験を実行する。ホストのサービスとネットワークは共有しない。AppImage の通常起動も調べる場合は、`KEYVEIL_TEST_IMAGE` に検証済みの AppImage の絶対パスを指定する。

```sh
nix develop --command cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-agent-poc --test managed distribution_switch_and_rollback_in_disposable_guest -- --ignored
```

`KEYVEIL_TEST_PACKAGED` を `1` にすると、同じクレートの `--test managed` の Pinentry ・ sudo ・ SSH ・ Git と `--test microvm` の `nh_switch_in_disposable_guest` でも、NixOS の配布パッケージを使用する。

## 機能ごとに残る依存

| 機能 | 必要なものと使えない場合の動作 |
| --- | --- |
| 常駐と表示権 | 同一ユーザーの Unix ソケットと絶対パスの `XDG_RUNTIME_DIR` を使う。デーモンに対象の `XDG_SESSION_ID` が渡らない場合、または system bus で logind の状態を取得できない場合は要求を拒否する |
| 表示と入力 | Wayland、layer shell、libwayland-client、libxkbcommon、フォントが必要。出力の追従・全画面判定・配列表示はコンポジターの IPC を使う。全画面時に隠す設定では状態不明でも隠す。Fcitx5 の入力方式とデスクトップ通知はセッションバスを使う |
| 認可用の表示先 | [システムサービスまたはユーザー起動のコンポジター](../phase-8-security/security.md#起動照合)を指定する。ユーザー起動では `SO_PEERPIDFD`、`GetUnitByPIDFD` と対象ユーザーからの `/proc/<PID>/exe` の参照が必要 |
| ローカルの AI Sudo | 専用 UID での時刻付きの表示確認、systemd ユーザーマネージャー、cgroup v2、procfs、制御端末、sudo が必要。取消に備え、専用サービスの `cgroup.events` を読めて `cgroup.kill` に書き込めることを起動前に確認する。PAM とキー登録はホストで管理する。認証拒否の判別とログ閲覧には journal の参照権限も必要 |
| タッチと装置 | sudo は待機ファイルと inotify、[OpenPGP](../phase-3-daemon/daemon.md#openpgp-のタッチ待機) は外部検出器、[SSH](../phase-5-credentials/credentials.md#署名のタッチ待機) は OpenSSH の AskPass 通知を使う。USB の sysfs で確認した Yubico 製品の接続だけではタッチを確定しない |
| 署名・接続 | [管理用の鍵と接続先](../phase-5-credentials/credentials.md#ssh-の応答先)、専用のエージェントが必要。Git のローカル指定はユーザー設定より優先される |
| GNOME Keyring ・ SSH 先の AI Sudo | Nix パッケージには `keyveil-keyring` と `keyveil-ssh-sudo` を収録。AppImage はどちらも収録しない |
| 実行元と差分 | procfs の祖先プロセスとハーネス別の設定・フックを参照する。`/nix/store` の照合は Nix ラッパーの識別に限る。識別できない場合は前回の引数を表示しない |

Nix パッケージの Claude フックは同じパッケージの CLI を直接呼ぶ。ソースの設定をそのまま使う場合だけ、CLI を PATH から解決する。

開発シェルは検証用に dbus-daemon、systemd-analyze、xkbcli、unshare を提供する。隔離画面での検証には、対象に応じて Sway、foot、grim、wl-clipboard、Niri、Xvfb などを別途用意する。

## 追加候補の経路別評価

以下は実装と一次資料に基づく評価。隔離環境での検証結果は経路ごとに後述する。現在の接続検出は `crates/core/src/usb/yubikey.rs` の Yubico VID `1050` に限定される。[P07](../poc/p07-touch/summary.md) で確認した FIDO 選択要求は試験プログラム自身が発行したもの。

| 対象 | 既存経路との関係と次の確認 |
| --- | --- |
| WebAuthn ・パスキー | [対応予定なし](../../spec.md#対応範囲)。ブラウザ由来のタッチ待機通知も対象外 |
| PIV | [yubico-piv-tool 連携](../../plugin/pkcs11/README.md)で `verify-pin` とタッチ待ちを分離。実機で[鍵ごとのタッチ方針](https://docs.yubico.com/yesdk/users-manual/application-piv/pin-touch-policies.html)と表示を照合する |
| PKCS#11 | [pkcs11-tool 連携](../../plugin/pkcs11/README.md)でユーザーと鍵操作の PIN に対応。[機器側の認証経路](https://docs.oasis-open.org/pkcs11/pkcs11-base/v2.40/os/pkcs11-base-v2.40-os.html)は維持。実機で YKCS11 の再認証とタッチ待ちを確認する |
| age ・ agenix | [YubiKey プラグイン](../../plugin/age/README.md) で復号時の PIN 要求とタッチ待ちに接続。実機で PIN 省略時と取消時を含む復号操作の確認が必要 |
| VPN | [OpenVPN の management-query-passwords](https://openvpn.net/community-docs/community-articles/openvpn-2-6-manual/) は管理チャネルへ入力を要求する。Keyveil からの回答と取消には専用の接続が必要 |
| KeePassXC | [データベースのキー認証](https://keepassxc.org/docs/KeePassXC_UserGuide#_database_settings)はアプリが扱う。[GUI と連携先](#keepassxc-の-gui-と連携先)の試験では SSH 鍵の登録・削除とブラウザ用プロキシの応答を確認した。Keyveil との直接連携と実機のタッチ待ちは未検証 |
| OTP | [Yubico OTP](https://developers.yubico.com/OTP/OTPs_Explained.html) など方式を特定してから評価する。Keyveil に OTP の生成・検証・専用要求経路はない。既存入力欄に渡す場合も、要求元が OTP を求めることと取消・期限の扱いを確認する |

### OpenVPN と KeePassXC の入力経路

この節と後述の実 AskPass UI の試験は認可移行前の記録。現行の [SSH AskPass](../phase-5-credentials/credentials.md#ssh-の応答先) はデスクトップから直接起動しても回答しない。

[Rust 試験](../../poc/credentials/tests/applications.rs)は bubblewrap で外部通信と実ホームを遮断する。試験用 UI からの回答と取消を、本体の `askpass::run` に渡す。本体モジュールをソース参照しており、アプリケーション側との接続は試験内のアダプターで行う。

```sh
nix develop -c nix shell nixpkgs#openvpn nixpkgs#keepassxc -c cargo test -j1 --locked --manifest-path poc/Cargo.toml -p poc-credentials --test applications -- --include-ignored
```

- 本体の AskPass が単一行の回答を返し、取消と改行を含む入力を拒否することを確認した。
- OpenVPN 2.6.23 は管理用 Unix ソケットで通常要求と static-challenge 付きの要求を区別し、それぞれ回答と取消の計 4 条件が成功した。回答はユーザー名とパスワード、追加質問への固定のダミー回答を `SCRV1` 形式で送り、管理チャネルの受理を確認した。取消時は回答を送らず、切断後にプロセスが終了した。VPN への接続と認証は対象外。追加質問の文面だけでは OTP の方式や期限を確定できない。
- KeePassXC CLI 2.8.0 では一時データベースを作成し、AskPass の取消で標準入力を閉じると解除に失敗した。次の起動で AskPass の回答を渡すと解除に成功した。

対象 3 件が成功。画面、表示権、ロック後の回答破棄はこの試験の対象外で、製品の専用連携は追加していない。

### OpenVPN と実 AskPass UI

外部通信を遮断し、OpenVPN 2.6.23 の管理用 Unix ソケットと実 SSH AskPass を専用 Sway ・実デーモン・模擬 logind で接続した。通常要求では入力後の Escape とロックで回答が破棄され、次の要求で管理チャネルがダミーのユーザー名とパスワードを受理した。

[追加質問の試験](../../poc/overlay/tests/openvpn.rs)では、`static-challenge` を受けてパスワードと追加回答を別々の画面に入力した。追加回答の入力後に Escape またはロックで取り消すと、先のパスワードも含めて認証コマンドを送らなかった。次の要求では異なる 2 値を `SCRV1` にまとめ、管理チャネルがユーザー名と回答を受理した。3 条件とも管理ソケット切断後に OpenVPN が終了した。接続処理は試験専用で、実 VPN の認証や OTP の方式・期限は未検証。

認可移行前の `keyveil-ssh-askpass` と `keyveild` を debug ビルドし、ソフトウェア Vulkan ドライバーの JSON を `VK_DRIVER_FILES` に指定して実行した。

```sh
nix develop -c nix shell nixpkgs#sway nixpkgs#openvpn -c cargo test --locked --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --test openvpn -- --ignored
```

### KeePassXC と実 AskPass UI

[隔離 Sway の試験](../../poc/overlay/src/bin/wayland/applications.rs)では、一時データベースと実 SSH AskPass、実デーモン、専用 logind の模擬バスを使う。Wayland の入力先への接続完了を待ち、専用画面だけに仮想入力を送る。入力後の Escape、入力中のロックはどちらも回答を返さず、データベースの解除に失敗した。次の要求では回答で解除でき、3 条件が成功した。

認可移行前の AskPass とデーモン、PoC の Wayland ドライバを用意し、Sway と KeePassXC CLI を使える開発シェルで実行した。

```sh
poc/target/debug/wayland target/debug/keyveil-ssh-askpass --applications target/debug/keyveild "$(command -v keepassxc-cli)"
```

CLI への回答の受け渡しは試験内で行う。製品に専用連携はない。

### KeePassXC の GUI と連携先

[KeePassXC 2.8.0 の隔離試験](../../poc/credentials/tests/keepassxc_gui.rs)では外部通信を遮断し、一時 HOME、専用 Xvfb、使い捨てのデータベースと SSH エージェントを使った。

- GUI のパスワード欄は KeePassXC が管理する。入力後に Ctrl+W で閉じると未解除のままで、開き直して入力を確定すると解除できた。
- データベースを開いたときに鍵を追加し、閉じたときに削除する設定で、専用エージェントの鍵は中止後 0 件、解除後 1 件、Ctrl+L でロック後 0 件、再解除後 1 件となった。鍵は試験ごとに生成した。
- `keepassxc-proxy` を通した `get-logins` は公開鍵交換前にエラー 3、交換成功後のロック中は 1、解除後も未関連付けのため 8 を返した。[エラー定義](https://github.com/keepassxreboot/keepassxc/blob/2.8.0/src/browser/BrowserMessageBuilder.h)と[要求の判定順](https://github.com/keepassxreboot/keepassxc/blob/2.8.0/src/browser/BrowserAction.cpp)を照合した。

この試験では Keyveil を起動していない。実 SSH 接続、ブラウザ拡張のペアリングと資格情報の送信は未検証。

```sh
nix develop -c nix shell nixpkgs#keepassxc nixpkgs#xorg-server nixpkgs#xdotool -c cargo test -j2 --locked --manifest-path poc/Cargo.toml -p poc-credentials --test keepassxc_gui -- --ignored
```

## 実行前フックの配布と登録

[#92](https://github.com/T4ko0522/keyveil/issues/92) の再検証では、現行 CLI を収めた最小 AppImage を FUSE と外部通信のない環境で使った。Claude Code と Codex は登録したコマンドから、OpenCode 2.6.7 と Pi 1.10.0 は実ハーネスから直接の昇格要求を拒否した。後者は通常操作と解除後の実行も確認した。

Pi では一時 HOME に Home Manager の 2 世代を順に適用した。`home.file.".pi/agent/extensions/keyveil-pre-tool-use.js".text` に拡張を指定し、実行先は隔離環境に配置した CLI とした。専用のモジュール設定は使っていない。

登録前と解除後は疑似 sudo が実行され、登録中だけ拒否された。登録中も通常操作は成功し、CLI からの登録・解除は終了コード 1 で管理対象のリンクを保持した。宣言を外した後も他の管理対象の拡張と利用者の拡張が残った。
