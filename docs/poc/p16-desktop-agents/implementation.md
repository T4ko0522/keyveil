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
nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test system_wide -- --ignored --nocapture
KEYVEIL_POLKITD=/絶対パス/lib/polkit-1/polkitd nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test real_authority -- --ignored --nocapture
```

Polkit の試験は Nix パッケージの polkituser を使用する構成を対象とする。

## VM でのユーザー認証

x86_64 Linux の KVM と Nix を使い、リポジトリのルートで次を実行する。

```sh
nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test vm -- --ignored
```

ネットワークを無効にした使い捨ての NixOS ゲスト内で、各一般ユーザーが専用の疑似端末を開き、同じ UID の pkttyagent を登録する。登録完了後、内蔵エージェントを無効にした pkexec で `id -u` を実行する。パスワード要求は端末で、実行結果は別の標準出力で確認する。

UID 1001 に別ユーザーのパスワードを渡すと終了コード 127 で標準出力は空だった。UID 1001 と 1002 が各自のパスワードで認証すると、両方とも終了コード 0 で標準出力は `0` と改行だけだった。

## 本体の systemd ユーザー要求

```sh
nix develop -c cargo build -p keyveil-credentials --bin keyveil-systemd-agent
KEYVEIL_SYSTEMD_AGENT="$PWD/target/debug/keyveil-systemd-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test password_agent keyveil_withdraws -- --ignored
```

一時ディレクトリで実際の `systemd-ask-password --user` と本体のエージェントを起動し、表示権の管理だけを模擬した。表示待ちで要求を削除すると接続が閉じた。次の要求で表示を拒否すると、入力値を返さずに要求が終了し、エージェントは監視を継続した。

## 本体の Polkit 登録と認証元の終了

libpolkit-agent と GLib を読み込める環境で次を実行する。Nix の場合は両パッケージのライブラリディレクトリを試験プロセスの `LD_LIBRARY_PATH` に含める。

```sh
nix develop -c cargo build -p keyveil-credentials --bin keyveil-polkit-agent
KEYVEIL_POLKIT_AGENT="$PWD/target/debug/keyveil-polkit-agent" nix develop -c cargo test --manifest-path poc/Cargo.toml -p keyveil-desktop-poc --test polkit keyveil_registers -- --ignored
```

隔離バスに logind と起動済みの Authority を模擬した。起動定義のない Authority に本体が登録し、複数 UID の選択画面を待つ間に Authority が名前を解放すると、要求が失敗して本体も終了した。PAM は起動していない。
