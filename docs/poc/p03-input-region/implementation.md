# P03　入力透過とフォーカスの検証

2026-12-19、Niri 26.04 で通常ウィンドウと同じ出力に Agent プレビューを 3 回、試験ファイルによるタッチ通知を 2 回表示した。表示前・表示中・終了後の focused-window と layers を比較。OnDemand では 5 回とも表示中に背面のフォーカスが外れ、プレビューでクリック前の keyboard enter を観測した。[Issue #2](https://github.com/T4ko0522/keyveil/issues/2)

表示専用のレイヤーを None に変更し、同じ 5 回でフォーカスを維持した。通常の Agent 表示では Wayland 入力領域がボタン 3 個に限定されていた。state テスト 26 件で入力領域、詳細表示、フォーカス状態別の Esc を含めて確認した。実際の背面アプリへのイベント転送は未確認。

続いて Rune の事前準備を有効にし、最初のバッファを表示する前にキーボード入力を解除、提示後に OnDemand へ変更した。実セッションで Agent と Touch の表示中に各 12 回観測し、背面ウィンドウのフォーカスを維持した。

Xvfb 内の Niri 26.04 で wev を全画面にし、各プレビューを重ねた。Rust から隔離先だけに入力し、操作領域外のクリック・ドラッグ・スクロールと Esc が wev に届くことを確認した。Agent の詳細ボタン、Touch の折りたたみボタンを押した後は Esc でレイヤーが消え、wev にフォーカスが戻った。Touch の Enter では表示を維持した。作業ツリーの state テスト 28 件が成功した。

並行変更を除いた af43b48 の overlay ではボタンが入力領域に含まれず、Touch の折りたたみボタンで回帰テストが失敗した。[Issue #4](https://github.com/T4ko0522/keyveil/issues/4) の修正でボタン、秘密入力、展開中のスクロール領域を明示した。対象の overlay ソースを切り出して state 26 件と input_regions 1 件が成功した。

修正後の Agent、Touch、Secret、Confirm を同じ隔離環境で個別に起動。全 4 画面で操作前の Esc は背面に届き、操作後は Esc で閉じて背面へ復帰した。Secret は試験文字を使用し、終了時に入力が空であることを確認した。

## 仮想 2 出力での切替

2026-12-20、`nix develop -c cargo build --offline --manifest-path poc/Cargo.toml -p keyveil-poc-overlay --bin wayland` で検証用バイナリを作成した。Sway 1.12、foot、grim を使い、専用のヘッドレス Sway と仮想ポインターで実行する。

`nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim -c poc/target/debug/wayland "$(nix build --no-link --print-out-paths .#preview)/bin/keyveil-preview" --basic` で Agent の表示先を第 1 出力に固定し、出力間を往復した。両方の端末で Sway の focused が切替先と一致し、パネルは第 1 出力に残った。

`--basic` を外し、[全画面判定の修正](https://github.com/T4ko0522/keyveil/issues/24)後の debug 版でも確認。通常の workspace 自体に fullscreen_mode が設定されるため、コンテナだけを判定する。全画面の開始でパネルが消え、解除で戻った。端末はフォーカスを維持した。

## テキスト選択とドラッグ

開発シェルで上記の検証バイナリと開発版プレビューをビルドし、`nix shell nixpkgs#sway nixpkgs#foot nixpkgs#grim nixpkgs#libxkbcommon nixpkgs#wl-clipboard -c poc/target/debug/wayland target/debug/keyveil-preview --edit` を実行した。

Sway 1.12 の専用出力（1280 × 720、等倍）で、コピーボタンによるコマンド全文、ダブルクリックと Ctrl+C による先頭の単語、ドラッグと Ctrl+C によるコマンドと日本語本文の一部を `wl-paste` で照合した。ヘッダーを 26 px 上へドラッグして離すと折りたたまれた。仮想入力とクリップボードは検証用ソケットだけを使用した。
