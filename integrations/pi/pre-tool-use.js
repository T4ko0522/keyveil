import { spawn } from "node:child_process"
const executable = "__KEYVEIL_EXECUTABLE__"
export default function (pi) {
  pi.on("tool_call", async event => {
    if (event.toolName !== "bash") return
    const denied = await new Promise(resolve => {
      const child = spawn(executable, ["pre-tool-use", "pi"], { stdio: ["pipe", "ignore", "ignore"] })
      const timer = setTimeout(() => { child.kill("SIGKILL"); resolve(false) }, 3000)
      child.on("error", () => { clearTimeout(timer); resolve(false) })
      child.on("close", code => { clearTimeout(timer); resolve(code === 2) })
      child.stdin.on("error", () => {})
      child.stdin.end(JSON.stringify({ hook_event_name: "PreToolUse", tool_name: "Bash", tool_input: event.input }))
    })
    if (denied) return { block: true, reason: "管理操作は keyveil sudo --impact '操作の影響' -- /絶対パス/コマンド 引数... で依頼してください。拒否・取消後は再試行しないでください。" }
  })
}
