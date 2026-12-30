import { BaseSideService } from '@zeppos/zml/base-side'

// Runs inside the Zepp app on the phone. inferN's controls answer only to the
// phone itself, so this must stay a loopback address.
const BASE = 'http://127.0.0.1:7777'
const SYSTEM = 'You answer on a smartwatch. Reply in plain text, in at most 20 words.'

async function call(path, body) {
  let response
  try {
    response = await fetch({
      url: BASE + path,
      method: body ? 'POST' : 'GET',
      headers: { 'Content-Type': 'application/json' },
      ...(body ? { body: JSON.stringify(body) } : {}),
    })
  } catch (error) {
    throw new Error(`Can't reach inferN on the phone: ${(error && error.message) || error}`)
  }

  if (response.status === 204) return null
  let data = response.body
  try {
    // Some phones return the body as a string.
    if (typeof data === 'string') data = JSON.parse(data)
  } catch (_) {
    throw new Error(`HTTP ${response.status}: ${String(data).slice(0, 100)}`)
  }
  if (!data || response.status >= 400) {
    throw new Error(`HTTP ${response.status}: ${(data && data.message) || 'no answer'}`)
  }
  return data
}

const canAnswer = (providers) => (providers || []).some((p) => p.ready)

const methods = {
  // The phone and its paired devices, trimmed to what the watch shows.
  async devices({ watch }) {
    // Lists the watch in inferN's Devices tab. Older versions have no such
    // route, and the watch works without it.
    await call('/accessories', watch).catch((error) => console.log('not listed:', error.message))
    const { me, peers } = await call('/state')
    return [
      { id: me.node_id, name: me.name, ready: canAnswer(me.providers) },
      ...peers.map((p) => ({ id: p.node_id, name: p.name, ready: p.online && canAnswer(p.providers) })),
    ]
  },

  async ask({ prompt, device }) {
    const outcome = await call('/infer', {
      prompt,
      system: SYSTEM,
      privacy: 'mesh',
      strategy: device ? { specific: device } : 'local_first',
      max_output_tokens: 80,
    })
    return { text: outcome.text, from: outcome.served_by.node_name }
  },
}

AppSideService(
  BaseSideService({
    onRequest(req, reply) {
      const method = methods[req.method]
      const work = method ? method(req.params || {}) : Promise.reject(new Error(`Unknown request: ${req.method}`))
      work.then(
        (data) => reply(null, { ok: true, data }),
        (error) => {
          console.log('inferN failed:', req.method, error.message)
          reply(null, { ok: false, error: error.message })
        },
      )
    },
  }),
)
