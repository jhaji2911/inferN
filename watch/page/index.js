import * as ui from '@zos/ui'
import { getDeviceInfo } from '@zos/device'
import { px } from '@zos/utils'
import { setPageBrightTime } from '@zos/display'
import { BasePage } from '@zeppos/zml/base-page'

const TIMEOUT_MS = 60000
const AUTO = { id: '', name: 'Auto', ready: true }

const WHITE = 0xffffff
const GREY = 0x9a9a9a
const RED = 0xff6b6b

const { createWidget, widget, prop, align, text_style } = ui

const DEVICE_BOX = { x: px(103), y: px(46), w: px(260), h: px(56) }
const ANSWER_BOX = { x: px(58), y: px(114), w: px(350), h: px(176) }

let deviceButton
let answer
let detail

const short = (name) => (name.length > 21 ? `${name.slice(0, 20)}...` : name)
const message = (error) => (error && error.message) || String(error)

Page(
  BasePage({
    state: { busy: false, devices: [], choice: 0 },

    build() {
      deviceButton = createWidget(widget.BUTTON, {
        ...DEVICE_BOX,
        radius: px(28),
        text: 'Auto',
        text_size: px(22),
        normal_color: 0x2c2c2e,
        press_color: 0x48484a,
        click_func: () => this.guard(() => this.nextDevice()),
      })
      answer = createWidget(widget.TEXT, {
        ...ANSWER_BOX,
        color: WHITE,
        text_size: px(28),
        align_h: align.CENTER_H,
        align_v: align.CENTER_V,
        text_style: text_style.WRAP,
        text: 'Connecting...',
      })
      detail = createWidget(widget.TEXT, {
        x: px(83),
        y: px(292),
        w: px(300),
        h: px(34),
        color: GREY,
        text_size: px(20),
        align_h: align.CENTER_H,
        align_v: align.CENTER_V,
        text: '',
      })
      createWidget(widget.BUTTON, {
        x: px(133),
        y: px(336),
        w: px(200),
        h: px(72),
        radius: px(36),
        text: 'Ask',
        text_size: px(30),
        normal_color: 0x4338ca,
        press_color: 0x2f2790,
        click_func: () => this.listen(true),
        // For places where Zepp has no voice input: hold to type instead.
        longpress_func: () => this.listen(false),
      })
      this.guard(() => this.loadDevices())
    },

    // A widget callback that throws fails silently on the watch, so put every
    // error on the screen and never leave the buttons locked.
    guard(action) {
      if (this.state.busy) return
      this.state.busy = true
      let work
      try {
        work = Promise.resolve(action())
      } catch (error) {
        work = Promise.reject(error)
      }
      work
        .catch((error) => this.show(message(error), RED, ''))
        .then(() => {
          this.state.busy = false
        })
    },

    show(text, color, note) {
      const size = text.length <= 70 ? 28 : text.length <= 105 ? 24 : 20
      const fitted = text.length > 150 ? `${text.slice(0, 147)}...` : text
      answer.setProperty(prop.MORE, { ...ANSWER_BOX, text: fitted, text_size: px(size), color })
      detail.setProperty(prop.MORE, { x: px(83), y: px(292), w: px(300), h: px(34), text: note })
    },

    send(method, params) {
      return this.request({ method, params }, { timeout: TIMEOUT_MS }).then((reply) => {
        if (!reply.ok) throw new Error(reply.error)
        return reply.data
      })
    },

    loadDevices() {
      this.show('Connecting...', GREY, '')
      const { deviceName, deviceSource } = getDeviceInfo()
      const watch = { id: `watch-${deviceSource}`, name: deviceName || 'Watch', kind: 'watch' }
      return this.send('devices', { watch }).then((devices) => {
        this.state.devices = [AUTO, ...devices]
        this.state.choice = 0
        this.show('Connected', WHITE, 'Tap Ask and speak')
      })
    },

    nextDevice() {
      const { devices } = this.state
      if (!devices.length) return this.loadDevices()
      this.state.choice = (this.state.choice + 1) % devices.length
      const device = devices[this.state.choice]
      deviceButton.setProperty(prop.MORE, { ...DEVICE_BOX, text: short(device.name) })
      this.show(device.name, WHITE, device.ready ? 'Ready' : "Can't answer right now")
    },

    // Opens Zepp's voice screen (or keyboard), then asks what was said.
    listen(voice) {
      if (this.state.busy) return
      try {
        const { keyboard, inputType } = ui
        // Only newer watches can say whether voice works here.
        const canCheck = keyboard && keyboard.checkVoiceInputAvailable
        const speak = voice && !(canCheck && !keyboard.checkVoiceInputAvailable())
        ui.createKeyboard({
          inputType: speak ? inputType.VOICE : inputType.CHAR,
          text: '',
          onComplete: (_, result) => {
            ui.deleteKeyboard()
            const question = String((result && result.data) || '').trim()
            if (question) this.guard(() => this.ask(question))
            else this.show("Didn't catch that", GREY, 'Tap Ask to try again')
          },
          onCancel: () => ui.deleteKeyboard(),
        })
      } catch (error) {
        this.show(message(error), RED, '')
      }
    },

    ask(question) {
      const device = this.state.devices[this.state.choice] || AUTO
      const started = Date.now()
      this.show(question, GREY, `Asking ${short(device.name)}...`)
      try {
        setPageBrightTime({ brightTime: TIMEOUT_MS })
      } catch (_) {
        // The answer still arrives if the screen dims.
      }
      return this.send('ask', { prompt: question, device: device.id }).then(({ text, from }) => {
        this.show(text, WHITE, `${short(from)} - ${((Date.now() - started) / 1000).toFixed(1)}s`)
      })
    },
  }),
)
