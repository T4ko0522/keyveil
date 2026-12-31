# keyveil sudo の実行元判別

対象はコマンドを発行したツール呼び出し。Provider はハーネスが API を送る先のサービス、Model はそのリクエストのモデル ID とする。OpenCode が OpenRouter 経由で Claude を呼ぶ場合は `opencode`、`openrouter`、OpenRouter に送ったモデル ID を表示する。ゲートウェイの転送先や実際の配備モデルまでは追跡しない。

[履歴](agent-sudo.md#診断と履歴)には CLI が判別した情報源を記録する。ローカルの[専用表示サービス](../../crates/cli/src/display/local/broker/submission.rs)は検出・推定を含む依頼元の情報をすべて申告として扱い、値がない項目は不明とする。

## 判別手順

1. `keyveil-agent` の `identify_current` で、近い祖先から順に実行ファイルを調べる。Node 経由は既知の CLI エントリーポイントを実行位置で照合する。任意の引数内の名前は使わない。直近のハーネスだけを採用し、外側のセッションから欠損を補わない。実行ファイルで決まらない場合は、競合のない環境マーカーだけを推定に使う。
2. 選んだハーネスの収集処理が、呼び出しに対応する情報と起動時の候補を分けて返す。セッション ID だけでターンを決めない。作業ディレクトリ、更新日時、コマンド文字列の一致で候補を選ばない。
3. 接続先の有効な URL が分かる場合は URL パーサーでホストを取り出し、既知のホストと完全一致させる。例として `openrouter.ai` は `openrouter`。未知の上書き先なら既定サービスへの推定を止める。互換 API の種類、モデル名、API キーの有無からは決めない。
4. 純粋な判定関数が項目ごとに下表の順で既存の `IdentityField` を返す。同順位で矛盾した場合は下位の自動候補も使わず、申告または不明にする。申告は常に `claim` に残す。表示・履歴専用とし、権限判定には使わない。

| Source | 採用条件 |
| --- | --- |
| Detected | 直近の実行ファイルまたは既知の Node エントリーポイント |
| Inferred | 環境マーカー、対応するターンの選択モデル、適用範囲が確認できた起動引数や設定。変更・再開で失効した候補は除外 |
| Declared | 対応する CLI 申告のみが残る |
| Unknown | 採用できる情報がない |

## 実装範囲

8 種の実行元の実行ファイル、既知の Node エントリーポイント、Nix のラッパー名を照合する。環境マーカーで実行元を推定するときは非空かどうかだけを使う。

| Harness | モデルの推定 | 接続先の推定 |
| --- | --- | --- |
| Codex | [呼び出し時の選択](#codex)（任意）、`--model`、`-m`、設定の `model` | `--oss`、`model_provider`、接続先 URL、標準の OpenAI |
| Claude Code | セッション選択、起動引数、設定・環境のモデル | クラウド切替、対応する URL、標準の Anthropic |
| OpenCode | プラグイン、起動引数、設定の provider/model、モデル ID の上書き | baseURL、OpenCode Zen を含む既知のサービス名 |
| Gemini CLI | `--model`、`-m` | `GOOGLE_GENAI_USE_VERTEXAI` と `GOOGLE_VERTEX_BASE_URL` または `GOOGLE_GEMINI_BASE_URL`、標準の Google |
| [Antigravity CLI](https://antigravity.google/docs/cli/reference/) | `--model` | [Google の標準接続先](https://antigravity.google/docs/business/networking/) 、`CLOUD_CODE_URL`、[`GOOGLE_GEMINI_BASE_URL`](https://antigravity.google/docs/install/?tab=cli) |
| [Cursor CLI](https://cursor.com/cli) | `--model` | `--endpoint`（`-e`）、`CURSOR_API_ENDPOINT`、既定の `api2.cursor.sh` の順 |
| [Pi](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/cli/args.ts) | 現在の選択、起動引数、設定のモデル（思考レベルを除く） | 選択した Provider と models.json の上書き |
| [T3 Code](https://github.com/pingdotgg/t3code/blob/main/docs/user/README.md) | 内側のエージェントに従う | 同左 |

Codex の起動設定は、引数（`-c`、`--config` を含む）、`--profile` で選択した `<name>.config.toml`、`$CODEX_HOME/config.toml`（既定は `~/.codex/config.toml`）の順で参照する。システム・管理・プロジェクトの設定は対象外。選択先の `model_providers.<id>.base_url` を照合し、OpenAI では `openai_base_url`、次に `OPENAI_BASE_URL` を手掛かりにする。未知の接続先や設定の解析失敗時は OpenAI と推定しない。

Antigravity CLI は `agy`、Cursor CLI は `cursor-agent` または[公式配布版](https://cursor.com/install)の `cursor-agent/versions/<version>/index.js` を実行する Node から検出する。`agent` という実行名だけでは判別しない。`CURSOR_AGENT` は IDE でも使われるため推定に限る。

両 CLI の実行元を検出した場合だけ、標準の接続先をそれぞれ `google`、`cursor` と推定する。モデル開発元は判別に使わない。Antigravity の API キーモード設定は読まないため、通常ログインで引き継いだ URL が実際には使われない場合がある。

T3 Code は `t3`、`t3code`、`t3code-desktop`、npm 版の起動スクリプトで検出する。`T3CODE_THREAD_ID` は他のエージェントのマーカーがないときだけ使う。[スレッド設定](https://github.com/pingdotgg/t3code/blob/main/docs/user/outside-agents.md)の `--provider` はドライバーの指定なので、T3 Code 単独では接続先やモデルを補完しない。

## 設定とセッションの連携

起動引数と設定ファイルの解決は自動で行う。OpenCode では設定の読み取りや解析に失敗すると、セッション情報があっても推定を見送る。セッション連携は以下の方法で有効になる。いずれも選択情報は `Inferred` とし、実際に送信されたリクエストの証明には使わない。Nix パッケージには下記の連携ファイルを `share/keyveil/integrations/` 以下に同梱する。

### Codex

既定では起動設定からモデル名を推定する。既存の実行前フックを登録済みでも、呼び出し時のモデルは記録・参照しない。

スレッドで選択したモデルを表示するには、[Codex の実行前フック](../phase-10-agent-integration/agents.md#連携のセットアップ)を登録し、Codex の `/hooks` で有効化と信頼確認を行う。Keyveil の `~/.config/keyveil/config.toml`（`XDG_CONFIG_HOME` 指定時はその配下の `keyveil/config.toml`）で次の設定を有効にする。

```toml
[agent_sudo]
codex_tool_model = true
```

祖先プロセスから Codex を検出し、[Bash の PreToolUse](https://developers.openai.com/codex/hooks) とシェルのセッション・スレッド・呼び出し ID がすべて一致した場合に限り、シェルを開いた時点の公開モデル名を優先する。照合できなければ起動設定から推定する。情報源は履歴の `identity.model_origin` で確認できる。呼び出し時の選択は `ToolCall`、起動設定は `Launch` で、推定できないときは省略する。

フックは本人専用の `XDG_RUNTIME_DIR` に ID の組み合わせのハッシュ、公開モデル名、時刻を最大 128 件保持する。10 分を過ぎた記録は参照せず、次の更新時に除く。`codex_tool_model` を無効にすると呼び出し時のモデルの記録・参照が止まり、起動設定からの推定と実行前フックの拒否判定は続く。

### Claude Code

[設定](https://code.claude.com/docs/en/settings)はユーザー、プロジェクト、ローカル、`--settings`、ローカル管理設定の順で上書きする。`--settings-sources` に従い、管理設定は `/etc/claude-code/managed-settings.json` と `managed-settings.d/*.json` を使う。サーバー配信や MDM の管理設定は取得しない。モデルは管理設定、`--model`、`ANTHROPIC_MODEL`、設定の `model` の順に参照する。

[フック設定](../../integrations/claude/settings.json)を既存の hooks に追加するか、`claude --settings /絶対パス/settings.json` で起動する。配布版の設定はパッケージ内の CLI を指定する。ソースの設定を直接使う場合は `keyveil` が PATH に必要。いずれも本人だけがアクセスできる `XDG_RUNTIME_DIR` を使う。[SessionStart と PostModelSwitch](https://code.claude.com/docs/en/hooks) の公開モデル名をセッション ID のハッシュ、Claude の PID と開始時刻で照合し、起動時の候補より優先する。開始通知にモデルがなければ起動時の候補を使う。未知モデルへの切替時は候補を取り消し、SessionEnd で一時ファイルを削除する。非同期通知の到着前やサブエージェント、フォールバック時には実際のモデルと異なることがある。

### OpenCode

[設定](https://opencode.ai/docs/config/)の JSON と JSONC を読み、ユーザー設定、`OPENCODE_CONFIG`、プロジェクト、`.opencode`、`OPENCODE_CONFIG_DIR`、`OPENCODE_CONFIG_CONTENT`、`/etc/opencode` の順で上書きする。起動引数の `-m` と `--model` は設定のモデル選択より優先する。モデル選択は `provider/model#variant` と `{providerID, model}` に対応し、モデル別の `settings.baseURL` と `modelID` を優先する。リモート設定やファイル・環境変数の埋め込みは展開しない。

[プラグイン](../../integrations/opencode/keyveil.js)を `~/.config/opencode/plugins/keyveil.js` に配置し、OpenCode を再起動する。[v2.6.4 の shell フック](https://github.com/anomalyco/opencode/blob/v2.6.4/packages/core/src/shell.ts)は呼び出し ID を受け取れない。プラグインはステップとツールのセッション・メッセージ ID を照合し、実行中の shell が一つの場合だけ候補を環境に渡す。Keyveil は呼び出し ID があり、子シェルの `OPENCODE_SESSION_ID` が一致する場合に候補を使う。同じセッション内の別シェルを完全には区別できない。

### Pi

[Pi の Bash ツール](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/src/core/tools/bash.ts)が渡す `PI_SESSION_ID`、`PI_PROVIDER`、`PI_MODEL` が揃えば現在の選択を優先する。`models.json` を解析できない場合もセッションの公開モデル名は残し、接続先は推定しない。それ以外は起動引数、プロジェクトの `.pi/settings.json`、エージェントの `settings.json` の順に参照する。保存セッションの再開時に現在の選択が得られなければ推定しない。接続先は `models.json` のモデルごとの上書き、Provider の URL、既知のサービス名の順に参照する。

## 収集の境界

公開モデル名は許可リストで照合する。Claude Code と Gemini CLI の標準接続先は実行元の検出時だけ補う。Antigravity の二つの URL が異なるサービスを示す場合は補わない。接続先の判別に API キーは使わない。認証ファイル・会話履歴の走査、外部 API への問い合わせは行わない。生の引数、セッション ID、URL は履歴に記録しない。
