# P20　常時監視を使わない表示先の照合

[ユーザーサービスの表示先 #114](https://github.com/T4ko0522/keyveil/issues/114) の標準 `niri-session` を維持し、root によるシステムバスの常時監視を外しても、通常の表示先照合と AI Sudo は動作した。照合サービスは要求中だけ root で動いた。[比較条件と結果](implementation.md)

本体では [P22](../p22-user-wayland/summary.md) を採用した。状態ファイルの置き換えと制御権の取得は一対一に対応しない。返却を伴わない再取得要求では世代の扱いが異なった。これは制御権の喪失を見落とした例ではない。

systemd 262.2 は[状態ファイルを内部用と明記](https://github.com/systemd/systemd/blob/v262.2/src/login/logind-session.c#L315-L410)し、[制御権の取得・返却時に保存の成否を確認しない](https://github.com/systemd/systemd/blob/v262.2/src/login/logind-session.c#L1470-L1526)。保存に失敗して以前のファイルが残ると、照合側は古い制御者の情報を区別できない。P20 は制御権の失効通知も発行せず、ブローカーの定期照合と引き渡し前の再照合に依存する。
