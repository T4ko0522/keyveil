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

## user namespace での実 Authority と system-wide 要求

非特権 user/mount namespace 内に tmpfs の `/run` を作り、systemd 259 の system-wide 要求を実行した。応答・取消・ 2 秒の期限切れ、要求ファイル・ソケットの回収、削除後の応答拒否を確認した。ホストの `/run` は変更しない。mount 前に起動元と実行先の namespace の識別子が異なることを検証する。

Polkit 128 は private D-Bus と tmpfs の `/etc`・`/var` を使って実 Authority を起動した。サービスの所有名取得を待ち、unix-process の登録、同じ接続からの重複拒否、別接続からの登録・解除拒否、元の接続からの解除と再登録を確認した。試験用の root と polkituser は同じ namespace UID を使うため、サービスユーザーの権限分離や非特権ユーザーの認証成功はこの試験の対象外。

```sh
nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test system_wide isolated_system_wide -- --ignored
KEYVEIL_POLKITD=/絶対パス/lib/polkit-1/polkitd nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test real_authority -- --ignored --nocapture
```

Polkit の試験は Nix パッケージの polkituser を使用する構成を対象とする。

## VM でのユーザー認証

Polkit と systemd の試験は [共通の microvm.nix 設定](../../../poc/microvm.nix)と [Rust の起動処理](../../../poc/microvm.rs)を使う。x86_64 Linux の KVM と Nix を用意し、リポジトリのルートで次を実行する。

```sh
nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test vm -- --ignored
```

ネットワークを無効にした使い捨ての NixOS ゲスト内で、各一般ユーザーが専用の疑似端末を開き、同じ UID の pkttyagent を登録する。登録完了後、内蔵エージェントを無効にした pkexec で `id -u` を実行する。パスワード要求は端末で、実行結果は別の標準出力で確認する。

UID 1001 に別ユーザーのパスワードを渡すと終了コード 127 で標準出力は空だった。UID 1001 と 1002 が各自のパスワードで認証すると、両方とも終了コード 0 で標準出力は `0` と改行だけだった。

## 本体の systemd ユーザー要求

この節と次の隔離 Sway の試験は、ユーザー向けの応答機能を廃止する前の記録。現行の `keyveil-systemd-agent` は `--user` を受け付けない。[システム全体向けの試験](#本体のシステム全体向け応答)を参照する。

```sh
nix develop -c cargo build -p keyveil-credentials --bin keyveil-systemd-agent
KEYVEIL_SYSTEMD_AGENT="$PWD/target/debug/keyveil-systemd-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test password_agent keyveil_withdraws -- --ignored
```

一時ディレクトリで実際の `systemd-ask-password --user` と本体のエージェントを起動し、表示権の管理だけを模擬した。表示待ちで要求を削除すると接続が閉じた。次の要求で表示を拒否すると、入力値を返さずに要求が終了し、エージェントは監視を継続した。

### 隔離 Sway での入力と中断

[P10 の手順](../p10-secret-input/implementation.md#実-cli-からのフォーカス要求と失効)で CLI、常駐処理、wayland を用意し、上記エージェントと同じ開発シェルで実行する。

```sh
nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim nixpkgs#libxkbcommon -c poc/target/debug/wayland target/debug/keyveil-systemd-agent --askpass --systemd
```

専用のコンポジターと模擬 logind で、実際のユーザー要求を同じエージェントへ 7 回送った。`--echo=no` では入力前後で入力欄の明るい画素数が変わらず、`masked` と `yes` では増えた。3 回とも入力値が一致した。Esc とロックでは出力なし、競合時は先着回答だけが返り、次の要求にも回答できた。

## 本体のシステム全体向け応答

上記のエージェントをビルド後に実行する。VM には x86_64 Linux の KVM と Nix が必要。

```sh
KEYVEIL_SYSTEMD_AGENT="$PWD/target/debug/keyveil-systemd-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test system_wide -- --ignored
KEYVEIL_SYSTEMD_AGENT="$PWD/target/debug/keyveil-systemd-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test password_vm -- --ignored
```

専用 namespace で `--system` と `--reply` を起動した。表示権が拒否されても要求は残り、別のエージェントの回答を受け付けた。

使い捨て NixOS VM では、[NixOS モジュール](../../../nix/nixos.nix) のソケットと `--reply` を使用した。画面側を模擬し、許可した UID 1001 から root の実要求への回答・取消が成功した。未許可の UID 1002 は拒否され、要求は継続した。

## 本体の Polkit 登録と認証元の終了

libpolkit-agent と GLib を読み込める環境で次を実行する。Nix の場合は両パッケージのライブラリディレクトリを試験プロセスの `LD_LIBRARY_PATH` に含める。

```sh
nix develop -c cargo build -p keyveil-credentials --bin keyveil-polkit-agent
KEYVEIL_POLKIT_AGENT="$PWD/target/debug/keyveil-polkit-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test polkit keyveil_registers -- --ignored
```

隔離バスに logind と起動済みの Authority を模擬した。起動定義のない Authority に本体が登録し、複数 UID の選択画面を待つ間に Authority が名前を解放すると、要求が失敗して本体も終了した。PAM は起動していない。

[P05 の VM](../p05-sudo-lifecycle/implementation.md#microvmnix-での実行) では実 logind と Polkit を使った。[会話試験](../../../poc/agent/src/bin/microvm/polkit.rs)は内蔵エージェントを無効にした pkexec から `id -u` を要求し、表示権の取得後に Keyveil の画面へ仮想キーボードで入力する。

同じ親プロセスで正しい入力、誤入力、正しい入力後の Escape、再認証を順に試した。成功時は終了コード 0 で root の UID を出力した。誤入力と Escape ではどちらも 127 で出力は空だった。各回で表示権は解放された。

Escape の試験で一度タイムアウトした。同じゲスト構成での再実行と、文字入力と確定・取消の間隔を空けた後の再検証は成功した。原因は未特定で、仮想入力のタイミングは固定している。

## SystemPrompter

`cargo test -j1 --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring` で、専用バスの登録競合・復帰、要求の照合・失効、子プロセスの完了検査の 4 件が成功した。実ライブラリを使う試験は別プロセスで実行し、親が試験 1 件成功と完了マーカーを照合する。0 件実行や処理の未実行は成功と扱わない。

### 実 GCR の秘密交換

```sh
KEYVEIL_GCR_LIBRARY=/絶対パス/libgcr-base-3.so.1 nix develop -c cargo test -j1 --offline --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring standard_library_dummy_input -- --ignored --nocapture
```

GCR 4 は `libgcr-4.so.4` を指定する。子プロセスだけに専用バスと一時 HOME ・ XDG ディレクトリを設定し、画面表示を無効にする。GCR 同梱の模擬画面が公開ダミー入力を供給し、`SystemPrompt`・`SystemPrompter` と秘密交換は実ライブラリを使う。通常のデスクトップのバス・資格情報は使用しない。

GCR 3.41.2 と 4.4.1 で次を確認した。

- 解除用入力と新規作成フラグ付き入力が往復し、確認と取消を区別できた。新規作成時の再入力 UI は模擬のため対象外。
- 同じ送信元で異なるコールバック、別送信元で同じコールバック、終了後の元の送信元からの要求が、入力を処理する前に拒否された。
- 表示を待つ送信元の切断でプロンプトが破棄され、その後に新しく要求すると準備完了になった。
- 入力処理中に要求元の接続を閉じ、`GCancellable` で明示的に失効させると、遅延したダミー入力は返らなかった。接続切断だけでクライアント側の待機が終わることは保証しない。

単一モードで次の要求を待機させると、両バージョンで `StopPrompting` 後は次の `PromptReady` が届き、先行送信元の切断後は 2 秒以内に届かなかった。[Issue #60](https://github.com/T4ko0522/keyveil/issues/60) の再現試験は通常の試験対象から除外している。

```sh
KEYVEIL_GCR_LIBRARY=/絶対パス/libgcr-base-3.so.1 nix develop -c cargo test -j1 --offline --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring queued_callback_resumes -- --ignored --nocapture
```

### 要求を個別に受け付けるプロンプター

2026-12-26、上記の切断後の停止を再確認した。GCR 4.4.1 の配布ソースでは、`on_caller_vanished` が要求を破棄した後に `prompt_next_ready` を呼ばず、明示的な `StopPrompting` の経路だけが次の要求を進めていた。

Rust の [プロンプター](../../../poc/desktop/tests/keyring/independent.rs)を追加し、公開 API の `GCR_SYSTEM_PROMPTER_MULTIPLE` で要求を個別に受け付ける。両バージョンで先行送信元の切断後も別要求を処理でき、別送信元から同じコールバックを呼ぶと拒否された。入力画面の直列化は Keyveil の表示権が担当する構成を検証する。

再実行は前節の `KEYVEIL_GCR_LIBRARY` を指定し、`--test keyring independent_requests_survive -- --ignored --nocapture` を実行する。実キーリングとの接続は次節の環境で `--test keyring independent_prompter_creates -- --ignored --nocapture` を指定する。どちらも専用バスを使い、名前空間隔離は[実キーリング試験](#隔離した実キーリング)に適用する。

### 隔離した実キーリング

```sh
KEYVEIL_GCR_LIBRARY=/絶対パス/libgcr-4.so.4 KEYVEIL_KEYRING_DAEMON=/絶対パス/gnome-keyring-daemon nix develop -c cargo test -j1 --offline --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring real_keyring_create -- --ignored --nocapture
```

GNOME Keyring 50.0 と GCR 3.41.2 ・ 4.4.1 の模擬画面で、従来モードと複数モードの両方が成功した。前節の秘密交換・切断試験と合わせ、各バージョンで 4 件を確認した。`bubblewrap --unshare-all --clearenv` で実ホーム・ネットワーク・ホストのバスを共有せず、mount と network namespace が起動元と異なることを子で照合する。Nix store、試験実行ファイル、D-Bus 設定を読み取り専用で公開し、ユーザー情報・実行時ディレクトリ・キーリングは隔離環境内に生成する。`GNOME_KEYRING_TEST_PROMPTER` を受け付ける試験対応のデーモンが必要。

Secret Service 経由でキーリングを作成し、Lock、Unlock の取消、Unlock の成功を確認した。取消時はロック状態を維持し、成功時は解除対象のパスが返った。作成時と解除時の入力フラグを模擬画面側で照合し、一時領域にキーリングファイルが生成されたことも確認した。

この試験のロックはキーリングの Lock であり、デスクトップのセッションロックとは別。入力画面は GCR 同梱の模擬型を使う。

### GCR と実 UI の結合

[表示アダプター](../../../crates/credentials/src/display/keyring.rs)は要求単位の表示権を持つ。GCR の非同期タスクには回答ハンドルを渡し、GCR が回答を受け取る直前に表示権と要求の失効を照合する。C 用の応答領域は標準の秘密交換へ渡した後に消去する。専用ソケットと本体の Manager で、正常回答・回答保持後のロック・要求元取消を比較する単体試験 2 件が成功した。

[Rust の GcrPrompt アダプター](../../../poc/desktop/tests/keyring/ui.rs)は試験用型のプロパティ処理を継承し、入力を Keyveil へ接続する。通常のユーザーセッションを共有せず、専用の Sway ・模擬 logind ・ keyveild を使う。Rune の終了状態がプロセス全体に残るため、会話ごとに新しいプロセスを起動する。

`cargo test -j1 --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring --no-run` が示す試験実行ファイルを `TEST_BINARY` に指定する。コンポジター用ハーネスのビルドは [P10](../p10-secret-input/implementation.md#パネル描画と連続要求)を参照する。

```sh
KEYVEIL_GCR_LIBRARY=/絶対パス/libgcr-4.so.4 nix develop -c nix shell nixpkgs#sway -c poc/target/debug/wayland "$TEST_BINARY" --credentials target/debug/keyveild real_gcr::ui::isolated_keyring_ui
```

両バージョンで、解除入力、新規作成の再入力不一致後の一致、入力中のロック、回答保持後のロック、ロック後の別値による新規要求の 5 会話が成功した。キーの送信は入力可能なフレームの提示を待つ。回答保持後のロックは、状態購読で daemon の `Locked` または `Revoked` を受信した確認後に応答を試し、秘密が返らないことを確かめた。

GCR 3.41.2 は正常完了マーカーの後に SIGSEGV で終了する [#76](https://github.com/T4ko0522/keyveil/issues/76) を再現した。非同期タスクの完了後も残り得る UI ワーカーを回収し、固定時間の待機を上記の通知への同期に変更した。変更後は GCR 3 で 3 回連続、計 15 会話が正常終了した。GCR 4.4.1 も同じ条件で再成功した。終了異常の単独原因は未特定。`keyring` 試験と Wayland ハーネスの Clippy、表示アダプターの単体試験も成功した。

本試験は実キーリングと実 UI を一続きにする経路、UI プロセスの補充を含む常駐方式、既存プロンプターとの切り替えを対象としない。本体への採用判断は [Phase 11](../../phase-11-desktop-auth/desktop-auth.md#採用判断) に残す。

### 待機要求の昇格後の自動入力

[製品の回帰試験](../../../poc/desktop/tests/keyring_product/queued_disconnect.rs)では、専用バスの先行要求が画面を表示し、後続の待ち件数が 1 になった後に先行プロセスを終了する。後続要求を作り直さず、パスワード 2 件と確認 1 件を完了させる。

自動入力の固定待機を調べるため、2 件目の入力前に、この試験が起動した broker の `--internal-ui` 子プロセスだけを 800 ms 停止して再開する。デーモンと Sway は動作を続ける。旧ドライバーはフォーカス要求の応答から 500 ms 後にキーを送り、後続への表示権移行後に 20 秒の入力待ちが時間切れになった。デーモンの応答はフォーカス要求の受付であり、入力先の描画完了までは待たない。

[入力ドライバー](../../../poc/overlay/src/bin/wayland/credentials.rs)を、入力欄のフォーカス済み背景が描画されるまで待つように変更した。変更後は遅延を入れた条件でも 3 回連続、計 9 要求が完了した。記録した遅延時の描画待ちは約 1.03〜1.06 秒だった。通常入力・再入力・ロック・取消・復帰・登録交代と、確認の許可・拒否・要求元消失後の復帰も成功し、対象の Clippy は警告なし。

開発シェルで GCR 4 の共有ライブラリを `KEYVEIL_GCR_LIBRARY` に指定する。`TEST_BINARY` には最初のコマンドが示す試験実行ファイルを指定する。

```sh
cargo test -j1 --locked --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test keyring_product --no-run
cargo build -j1 --locked --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland
nix shell nixpkgs#sway-unwrapped nixpkgs#grim -c poc/target/debug/wayland "$TEST_BINARY" --credentials target/debug/keyveild product_queued_request_survives_displayed_caller_disconnection
```

製品の `keyveil-keyring` と `keyveild` を事前にビルドする。以前の 2 試行はフォーカス状態の記録がなく、今回と同じ原因だったかは確定できない。
