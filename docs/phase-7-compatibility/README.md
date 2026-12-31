# Phase 7　対応環境の拡張

NixOS の [PC/SC #119](https://github.com/T4ko0522/keyveil/issues/119)・[公開鍵登録 #120](https://github.com/T4ko0522/keyveil/issues/120) と Home Manager の [Git 署名 #121](https://github.com/T4ko0522/keyveil/issues/121)・[起動順 #122](https://github.com/T4ko0522/keyveil/issues/122) に対応。[生成設定と構成切り替え](compatibility.md#nixos-と-home-manager-の設定)に加え、[仮想カードでの Git 署名](../poc/p19-managed-agent/implementation.md#pcsc-の接続制限)を確認した。実機の YubiKey は未検証。[同梱プラグイン #124](https://github.com/T4ko0522/keyveil/issues/124) は [3 構成の依存とサイズ](compatibility.md#nix-のプラグイン同梱と依存)を比較した。

`v1.0.0` の配布に向け、本体 13 クレートと PoC が参照する本体 6 クレートの版を `cargo metadata --locked` で確認した。Nix の `default` と `linux` も `1.0.0` と評価された。

[製品仕様](../../spec.md)・導入手順・検証記録を現行実装と照合し、認可移行前の実測と AppImage のリリース別の制約を明記した。見出しの参照切れ 4 件を修正し、Markdown 101 件の内部リンク、関連する Rust 試験、NixOS と Home Manager の設定評価、AppImage の設定例 2 通りの配置計画を確認した。

[AppImage のユーザー起動の表示先 #114](https://github.com/T4ko0522/keyveil/issues/114) と [AI Sudo のパスワード入力 #112](https://github.com/T4ko0522/keyveil/issues/112) に対応。Debian 13 と Sway の[隔離 VM](compatibility.md#検証範囲)で両方の所属先について、通常の sudo と AI Sudo の認証、表示先不一致の拒否、撤去を確認した。

[ユーザー起動の表示先 #114](https://github.com/T4ko0522/keyveil/issues/114) の検証条件を[配布設定](compatibility.md#ユーザー起動の表示先を配布する場合)に分離した。接続役、NixOS モジュール、実行ファイルと logind の関連試験 59 件が通過。隔離した名前空間でストア外の実行ファイルを使い、両方の検証条件で同じソケットを選択できた。

[AppImage 用の設定例](../../prompts/distribution/config.toml)を現行の全 35 項目と照合した。初期設定とコメントを外した例は現行実装と配布版 v0.1.0 で読み込みに成功。標準・変更後の保存先でファイルの欠落と不正な設定を検出し、初期状態で全プラグインが無効になることを確認した。

NixOS の手動導入と AI 経由の導入を[フル構成](../../prompts/distribution/nixos.md)に一本化し、不要な項目は `false` で残す。単独・組み込みの両構成で追加連携を無効にした場合も評価が通り、認可ソケット、待機ファイル指定、Claude Code のフックが生成されないことを確認した。

x86_64-linux で Home Manager の単独・組み込み構成を評価し、生成した TOML の 4 プラグインとタッチ通知、Claude Code の 3 フック、システム側のソケット定義を確認した。実機での表示・認証は未確認。

NixOS 以外の[導入案内](../../install.md)を更新。Sway 1.12、Niri 26.04、Hyprland 0.57.2 で設定例の構文を検証した。AppImage v0.1.0 の展開実行で導入計画、systemd と Git の設定出力、プラグインの有効化・解除を確認。[AI Sudo のパスワード入力 #112](https://github.com/T4ko0522/keyveil/issues/112)に必要なファイルは未収録。実機の認証は未検証。

[NixOS の導入手順](../../prompts/distribution/nixos.md)に組み込み構成の例と別 Flake 間のリビジョン指定を追加し、README の SSH 設定を修正した。x86_64-linux で Home Manager の単独・組み込み両構成を評価し、組み込み構成で認可 5 経路のソケット定義を確認した。実機には未適用。

[AppImage の自動公開](compatibility.md#appimage-の作成)を追加。actionlint と GitHub CLI を模擬した新規作成・更新・下書き公開・チェックサム不一致の試験が通過した。[v0.1.0 の公開](https://github.com/T4ko0522/keyveil/actions/runs/52332484076)と x86_64 版の SHA-256 の一致を確認した。

[AppImage からの認可サービス導入と撤去](../../prompts/distribution/appimage.md#認可サービスの設定)に対応。[配布版の検証](compatibility.md#検証範囲)を完了。実機の Wayland セッションでの認証成功は未確認。

[表示セッションの照合 #101](https://github.com/T4ko0522/keyveil/issues/101) で、ホストの D-Bus 設定がない場合に [CI](https://github.com/T4ko0522/keyveil/actions/runs/52255053162) と同じ 11 件の失敗を再現した。[テスト専用の設定](../../crates/daemon/tests/private-session.conf)に切り替え、同じ隔離環境で 12 件すべてが通過した。

[認可移行 #101](https://github.com/T4ko0522/keyveil/issues/101) の [PR #102](https://github.com/T4ko0522/keyveil/pull/102) で age が廃止済みの入力 API を参照していた。PIN 送信後も同じ画面でタッチとカード操作の完了を待つよう修正した。Clippy、関連する Rust 試験と age の Nix ビルドが通過し、隔離 VM で age の送信・取消・ロック・切断と直後の再入力を計 8 件確認した。

[認可サービスの導入と復旧](compatibility.md#認可サービスの導入と復旧)を配布方法別に整理した。デスクトップへの AskPass と Pinentry の直接指定は廃止した。

初回リリース以降も[環境別・経路別の評価](compatibility.md)を継続し、確認した範囲を対応表に残す。

[KeePassXC の GUI と連携先](compatibility.md#keepassxc-の-gui-と連携先)で、解除の中止と再試行、SSH 鍵の登録・削除・再登録、ブラウザ用プロキシの公開鍵交換と未関連付け時の拒否を確認した。

[実行前フック](compatibility.md#実行前フックの配布と登録)を FUSE なしの最小 AppImage と Home Manager で検証した。

[OpenVPN と実 AskPass](compatibility.md#openvpn-と実-askpass-ui) で通常要求と追加質問を検証した。追加質問の取消・ロック時は回答を送らず、次の要求で両方の入力を管理チャネルが受理した。KeePassXC CLI でも取消・ロック・再要求を確認した。

[FUSE を使えない環境での Git 署名 #96](https://github.com/T4ko0522/keyveil/issues/96) の起動条件を設定出力に追記。隔離した最小 AppImage で Git から OpenPGP と SSH のダミーヘルパーを起動し、実鍵は使用していない。

[隔離試験](compatibility.md#openvpn-と-keepassxc-の入力経路)を既存の AskPass 応答処理に接続し、対象 3 件が成功。KeePassXC CLI は実 AskPass UI と表示権を使い、取消、入力中ロック、次の要求での解除も確認した。VPN 認証と OTP の方式判定は未検証。

[配布版の固定リンクと再読み込み #68](https://github.com/T4ko0522/keyveil/issues/68) を修正。通常版の unit 検証と Debian での AppImage 展開試験が成功。通常版との相互切り替えでもロック中の待機を確認した。FUSE はマウントを拒否された。共通の PIN 応答試験を含む age と PKCS#11 の Nix ビルドも通過した。

[age のパネル切替 #57](https://github.com/T4ko0522/keyveil/issues/57) を修正。隔離 Sway でダミー PIN の送信後、同じ表示権のまま「処理中」、タッチ案内、青いチェックへ進むことを確認した。PKCS#11 でも模擬のカード操作で完了表示と自動終了を確認し、完了通知のない切断ではチェックが出なかった。両プラグインのビルドと配布版 PIV ・ PKCS#11 の模擬試験 7 件が通過。変更後の実カード操作は未確認。

外部ツール 3 件の入力経路を照合し、[ローカルパッチを維持する](../adr/0003-upstream-plugin-integration.md)と決めた。

[PIV ・ PKCS#11](../../plugin/pkcs11/README.md) を実装。隔離 Sway と模擬トークンで両コマンドの PIN 入力とタッチ方針ごとの通知、PKCS#11 の再認証と残り 1 回・ロック時の停止を確認した。画面を別プロセスに分けて[終了待ちの警告](https://github.com/T4ko0522/keyveil/issues/51#issuecomment-8013232208)を解消した。[実機で PIV PIN の照合と PKCS#11 のログイン・一覧取得](../phase-6-desktop/hardware.md#認証経路)に成功した。鍵ごとの再認証は実機未確認。

[age と agenix の YubiKey 連携](../../plugin/age/README.md) は PKCS#11 の Rust ライブラリで PIV PIN とタッチ表示を共通化した。C 用の処理を別の crate に分け、age 単独では PKCS#11 のツールが入らないことを確認した。両パッケージのビルド、age 1.4.0 での暗号化、表示の取消・切断、模擬トークン試験に成功。[実機では age での復号](../phase-6-desktop/hardware.md#認証経路)を確認した。agenix 経由は未確認。

[署名と常駐用の設定出力](../phase-6-desktop/desktop.md#home-manager-を使わない場合)を追加し、Git の優先設定とコンポジターの競合を診断できるようにした。設定の読み戻し、unit の検証、Niri の実セッション照会と隔離環境での失効試験に成功。実機の設定は未変更。

[隔離した Hyprland での検証](../poc/p15-compatibility/implementation.md) で全画面判定、ホバー時の入力先、連続する AskPass での[同一座標の再クリック](https://github.com/T4ko0522/keyveil/issues/40)を確認した。物理入力は未検証。

ホストコマンドの実行、logind の接続情報、コンポジターの選択、Nix ラッパーの識別、Rune の入力制御をそれぞれ集約した。実機での切り替えと追加環境の確認は [移行判断](../adr/0002-host-integration.md) に残した。

- [作業計画と検証範囲](compatibility.md)
- [関連する製品仕様](../../spec.md)

[再レビューで見つかった問題](https://github.com/T4ko0522/keyveil/issues/38) を修正し、配布先選択、診断、接続先、実行元判定を再検証した。ホストの PATH を引き継がない開発シェルでセッションと通知、隔離 Sway で SSH AskPass の失効を確認した。

追加候補の[経路別評価](compatibility.md#追加候補の経路別評価)で実装と一次資料を照合した。WebAuthn とパスキーを対応予定から外した。

パスワードのみの環境と YubiKey を使う環境を当面の検証対象とし、YubiKey の USB 検出を分離した。タッチ待ちの通知は機種を限定しない表現に変更し、日英の文言と接続状態の遷移を自動テストで確認した。[キーなしの入力・取消](../phase-2-overlay/overlay.md#キーのない環境での入力)と、隔離した常駐処理から通知・読み上げに渡す待機文言を確認した。[YubiKey 5C NFC の実機](../poc/p07-touch/implementation.md#openpgp-の待機通知)で PIN 入力とタッチ待ちを区別できた。分離後の接続・取り外しは実機未検証。

[導入プロンプト](../../install.md)で 5 ディストリビューションと Niri、Sway、Hyprland の事前準備を本体導入から分離した。認証先と診断項目を実装と照合し、生成設定の扱いをレビューした。

NixOS Module の有効・無効と Home Manager の役割分担を評価した。[AppImage](compatibility.md#appimage-の作成) は Debian 12 で CLI と Pinentry の展開実行を確認。権限昇格禁止の環境で FUSE マウントが拒否されたため、常駐用 unit では展開実行を指定した。固定リンクの検証と systemd-analyze による unit の確認に成功。次は通常の FUSE 起動と実セッションでの常駐・認証を確認する。

認可移行前の [NixOS への導入](../../prompts/distribution/nixos.md)では、Home Manager 単独の設定を確認した。README に最小構成を掲載した。構成評価 4 件でパッケージ選択、常駐設定、個別連携を確認した。実機には未適用。

本体を Apache-2.0 とし、Nix と AppImage に本体と T3 Code のライセンスを追加した。Cargo 7 クレートと Nix 2 アーキテクチャのメタデータを確認し、テスト用 AppImage でライセンス原文との一致を確認した。

`nix flake check` に配布パッケージ 4 種と Home Manager ・ NixOS の検証を追加した。両アーキテクチャで評価し、x86_64 でモジュール 4 件と関連テスト 7 件の成功を確認した。配布パッケージの一括ビルドは CI で実行する。

[cf-edgeNix への公開](../../.github/workflows/publish-cache.yml)を main の CI 成功後と手動実行に限定した。actionlint、設定状況ごとの分岐、公開対象と `packages.x86_64-linux.default` のビルド定義の一致を確認した。[修正後の CI](https://github.com/T4ko0522/keyveil/actions/runs/51338657828) で署名とキャッシュ公開まで成功した。

[追加認証を含む AppImage](https://github.com/T4ko0522/keyveil/actions/runs/51330341440) の通常起動と展開実行が CI で成功した。成果物の SHA-256 を確認し、ネットワークを切った [4 環境](compatibility.md#検証範囲) で同じ Rust 試験を実行した。実セッションの認証は未検証。

[キャッシュ公開の失敗 #47](https://github.com/T4ko0522/keyveil/issues/47) を修正。深さ 1 の一時コピーで revCount の取得失敗を再現し、公開ジョブの Keyveil だけ全履歴を取得するよう変更した。ロック生成、既定パッケージとのビルド定義の一致、actionlint を確認した。
