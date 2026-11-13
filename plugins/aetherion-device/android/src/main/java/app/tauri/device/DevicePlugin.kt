package app.tauri.device

import android.app.Activity
import android.content.Context
import android.net.wifi.WifiManager
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.genai.common.FeatureStatus
import com.google.mlkit.genai.prompt.Generation
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking

@InvokeArg
class GenerateArgs {
    lateinit var prompt: String
}

/**
 * Exposes AICore / Gemini Nano to the mesh, and holds the Wi-Fi MulticastLock so
 * the Rust mDNS daemon can send and receive multicast on the LAN.
 */
@TauriPlugin
class DevicePlugin(private val activity: Activity) : Plugin(activity) {

    private val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())
    private var multicastLock: WifiManager.MulticastLock? = null
    private var downloading = false

    override fun load(webView: WebView) {
        super.load(webView)
        // Hold the lock for the app's lifetime so mDNS discovery works.
        try {
            val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            multicastLock = wifi.createMulticastLock("aetherion").apply {
                setReferenceCounted(true)
                acquire()
            }
        } catch (_: Exception) {
            // Discovery simply won't work; the node still runs for direct pairing.
        }
    }

    @Command
    fun status(invoke: Invoke) {
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val model = Generation.getClient()
                when (runBlocking { model.checkStatus() }) {
                    FeatureStatus.AVAILABLE -> ret.put("available", true)
                    FeatureStatus.DOWNLOADABLE -> {
                        // Kick off the Gemini Nano download once; report progress on
                        // the next status refresh. AICore manages the transfer.
                        if (!downloading) {
                            downloading = true
                            launch {
                                try {
                                    model.download().collect { }
                                } catch (_: Exception) {
                                } finally {
                                    downloading = false
                                }
                            }
                        }
                        ret.put("available", false)
                        ret.put("detail", "downloadable; download started")
                    }
                    FeatureStatus.DOWNLOADING -> {
                        ret.put("available", false)
                        ret.put("detail", "Gemini Nano is downloading")
                    }
                    else -> {
                        ret.put("available", false)
                        ret.put("detail", "Gemini Nano unavailable on this device")
                    }
                }
            } catch (e: Exception) {
                ret.put("available", false)
                ret.put("error", e.message ?: "AICore not accessible")
            }
            invoke.resolve(ret)
        }
    }

    @Command
    fun generate(invoke: Invoke) {
        val args = invoke.parseArgs(GenerateArgs::class.java)
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val model = Generation.getClient()
                val response = runBlocking { model.generateContent(args.prompt) }
                ret.put("text", response.candidates.firstOrNull()?.text ?: "")
            } catch (e: Exception) {
                ret.put("error", e.message ?: "AICore generate failed")
            }
            invoke.resolve(ret)
        }
    }
}
