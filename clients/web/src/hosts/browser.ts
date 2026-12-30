import { capabilities, EngineError, openSession } from "@xlfix/sdk"
import workerSource from "@xlfix/sdk/worker.js?raw"
import type { ClientHost } from "../host"

const encoded = document.getElementById("engine")!.textContent!

export const browser: ClientHost = {
  ...capabilities(),
  open(file, events) {
    if (!(file instanceof File)) throw new EngineError("INVALID_REQUEST")
    const url = URL.createObjectURL(new Blob([workerSource], { type: "text/javascript" }))
    try {
      const session = openSession({
        encoded, createWorker: () => new Worker(url), collectPerformance: true, ...events
      })
      return {
        capabilities: () => session.capabilities(),
        analyze: () => session.analyze(file),
        preview: options => session.preview(options),
        execute: (plan, confirmed) => session.execute(plan, confirmed),
        cancel: () => session.cancel(),
        dispose() {
          session.dispose()
          URL.revokeObjectURL(url)
        }
      }
    } catch (error) {
      URL.revokeObjectURL(url)
      throw error
    }
  }
}
