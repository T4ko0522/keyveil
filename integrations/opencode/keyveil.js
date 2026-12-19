// OpenCode v2.6 plugin. Keep only routing metadata for the current assistant step.
export default {
  id: "keyveil",
  async setup(ctx) {
    const steps = new Map()
    const shells = new Map()
    const events = ctx.event.subscribe({
      types: ["session.step.started", "session.deleted", "session.execution.succeeded",
              "session.execution.interrupted", "session.execution.failed"],
    })
    const watch = async () => {
      for await (const { type, data } of events) {
        const { sessionID, assistantMessageID, model } = data
        if (type === "session.step.started") {
          steps.set(sessionID, { assistantMessageID, provider: model.providerID, model: model.id })
        } else {
          steps.delete(sessionID)
          for (const [key, call] of shells) if (call.sessionID === sessionID) shells.delete(key)
        }
      }
    }
    void watch().catch(() => { steps.clear(); shells.clear() })
    const key = e => JSON.stringify([e.sessionID, e.messageID, e.id])
    await ctx.tool.hook("execute.before", e => {
      if (e.tool !== "shell") return
      const step = steps.get(e.sessionID)
      shells.set(key(e), { sessionID: e.sessionID, callID: e.id,
        step: step?.assistantMessageID === e.messageID ? step : undefined })
    })
    await ctx.tool.hook("execute.after", e => { shells.delete(key(e)) })
    await ctx.shell.hook("create.before", ({ env }) => {
      for (const suffix of ["SESSION", "CALL", "PROVIDER", "MODEL"])
        delete env["KEYVEIL_OPENCODE_" + suffix]
      // OpenCode sets OPENCODE_SESSION_ID after this hook. Rust checks it independently.
      if (shells.size !== 1) return
      const [{ sessionID, callID, step }] = shells.values()
      if (!step?.provider || !step.model || !callID) return
      Object.assign(env, {
        KEYVEIL_OPENCODE_SESSION: sessionID,
        KEYVEIL_OPENCODE_CALL: callID,
        KEYVEIL_OPENCODE_PROVIDER: step.provider,
        KEYVEIL_OPENCODE_MODEL: step.model,
      })
    })
  },
}
