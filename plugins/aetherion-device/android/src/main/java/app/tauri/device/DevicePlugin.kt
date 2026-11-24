package app.tauri.device

import android.Manifest
import android.app.Activity
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.bluetooth.le.BluetoothLeAdvertiser
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.graphics.Matrix
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.util.Base64
import android.view.HapticFeedbackConstants
import androidx.exifinterface.media.ExifInterface
import com.google.android.gms.tasks.Tasks
import com.google.mlkit.vision.common.InputImage
import com.google.mlkit.vision.text.TextRecognition
import com.google.mlkit.vision.text.latin.TextRecognizerOptions
import java.io.ByteArrayInputStream
import android.content.pm.PackageManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.ParcelUuid
import android.webkit.WebView
import app.tauri.annotation.Command
import app.tauri.annotation.InvokeArg
import app.tauri.annotation.Permission
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.mlkit.genai.common.FeatureStatus
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import com.google.mlkit.genai.prompt.GenerateContentRequest
import com.google.mlkit.genai.prompt.Generation
import com.google.mlkit.genai.prompt.ImagePart
import com.google.mlkit.genai.prompt.TextPart
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import java.util.UUID
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

@InvokeArg
class GenerateArgs {
    lateinit var prompt: String
}

@InvokeArg
class RecognizeArgs {
    lateinit var data: String
}

@InvokeArg
class DescribeArgs {
    lateinit var data: String
    var prompt: String = "Describe this image."
}

@InvokeArg
class NotifyArgs {
    var key: String = ""
    var title: String = ""
    var body: String = ""
    var critical: Boolean = false
}

@InvokeArg
class CancelArgs {
    var key: String = ""
}

@InvokeArg
class HapticArgs {
    var kind: String = "tick"
}

@InvokeArg
class SensorReadArgs {
    /** light, pressure, vibration, ambient_temperature, humidity or battery_temperature. */
    var sensor: String = ""
}

@InvokeArg
class BleSensorArgs {
    /** BTHome v2 service-data payload in hex; empty stops broadcasting. */
    var payload: String = ""
}

@InvokeArg
class BleAdvertiseArgs {
    lateinit var payload: String
}

/**
 * Exposes AICore / Gemini Nano to the mesh, holds the Wi-Fi MulticastLock so
 * mDNS discovery works, and advertises a BLE pairing payload so a peer can pair
 * without typing a code.
 */
@TauriPlugin(
    permissions = [
        Permission(
            strings = [
                Manifest.permission.BLUETOOTH_ADVERTISE,
                Manifest.permission.BLUETOOTH_CONNECT,
                Manifest.permission.BLUETOOTH_SCAN,
                Manifest.permission.ACCESS_LOCAL_NETWORK,
            ],
            alias = "ble",
        )
    ]
)
class DevicePlugin(private val activity: Activity) : Plugin(activity) {

    private val scope = CoroutineScope(Dispatchers.Main + SupervisorJob())
    private var multicastLock: WifiManager.MulticastLock? = null
    private var downloading = false

    private var gattServer: BluetoothGattServer? = null
    private var advertiser: BluetoothLeAdvertiser? = null
    @Volatile
    private var bleChunks: List<ByteArray> = emptyList()

    @Volatile
    private var hotspot: WifiManager.LocalOnlyHotspotReservation? = null

    override fun load(webView: WebView) {
        super.load(webView)
        try {
            val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            multicastLock = wifi.createMulticastLock("aetherion").apply {
                setReferenceCounted(true)
                acquire()
            }
        } catch (_: Exception) {
        }
    }

    // ---- AICore -------------------------------------------------------------

    @Command
    fun status(invoke: Invoke) {
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val model = Generation.getClient()
                when (runBlocking { model.checkStatus() }) {
                    FeatureStatus.AVAILABLE -> ret.put("available", true)
                    FeatureStatus.DOWNLOADABLE -> {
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

    /** What this device's Gemini Nano reports about itself, not what we assume. */
    @Command
    fun capabilities(invoke: Invoke) {
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val model = Generation.getClient()
                fun <T> ask(block: suspend () -> T): T? = try { runBlocking { block() } } catch (_: Exception) { null }
                ask { model.getBaseModelName() }?.let { ret.put("baseModel", it) }
                ask { model.getTokenLimit() }?.let { ret.put("tokenLimit", it) }
                ask { model.isStructuredOutputFeatureAvailable() }?.let { ret.put("structured", it) }
                ask { model.isSystemPromptAvailable() }?.let { ret.put("systemPrompt", it) }
            } catch (e: Exception) {
                ret.put("error", e.message ?: "AICore not accessible")
            }
            invoke.resolve(ret)
        }
    }

    /** Ask Gemini Nano about a picture. Throws if the device's model takes no images. */
    private fun describeBitmap(bitmap: Bitmap, prompt: String, maxTokens: Int): String {
        val model = Generation.getClient()
        val request = GenerateContentRequest.Builder(ImagePart(bitmap), TextPart(prompt)).apply {
            temperature = 0f
            seed = 42
            maxOutputTokens = maxTokens
        }.build()
        val response = runBlocking { model.generateContent(request) }
        return response.candidates.firstOrNull()?.text ?: ""
    }

    @Command
    fun describeImage(invoke: Invoke) {
        val args = invoke.parseArgs(DescribeArgs::class.java)
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val bytes = Base64.decode(args.data, Base64.DEFAULT)
                val bitmap = decodeUpright(bytes) ?: throw IllegalArgumentException("This is not an image Android can read")
                // Keep the longest side modest: the on-device model resizes anyway.
                val scale = 1280f / maxOf(bitmap.width, bitmap.height)
                val sized = if (scale < 1f) Bitmap.createScaledBitmap(bitmap, (bitmap.width * scale).toInt(), (bitmap.height * scale).toInt(), true) else bitmap
                ret.put("text", describeBitmap(sized, args.prompt, 300))
            } catch (e: Exception) {
                ret.put("error", e.message ?: "image description failed")
            }
            invoke.resolve(ret)
        }
    }

    /**
     * Self-test: draw a label, ask Gemini Nano to read it, check the answer.
     * The phone only advertises vision if this passes.
     */
    @Command
    fun visionProbe(invoke: Invoke) {
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            val started = System.currentTimeMillis()
            try {
                val bitmap = Bitmap.createBitmap(720, 240, Bitmap.Config.ARGB_8888)
                val canvas = Canvas(bitmap)
                canvas.drawColor(Color.WHITE)
                val paint = Paint(Paint.ANTI_ALIAS_FLAG).apply { color = Color.BLACK; textSize = 96f; isFakeBoldText = true }
                canvas.drawText("RELAY K2  6.5", 40f, 150f, paint)
                val answer = describeBitmap(bitmap, "Read the text in this image. Reply with only the text.", 40)
                val seen = answer.uppercase().replace(" ", "")
                ret.put("ok", seen.contains("K2") && seen.contains("6.5"))
                ret.put("answer", answer.take(120))
            } catch (e: Exception) {
                ret.put("ok", false)
                ret.put("error", e.message ?: "this device's model does not take images")
            }
            ret.put("ms", System.currentTimeMillis() - started)
            invoke.resolve(ret)
        }
    }

    // ---- BLE pairing peripheral --------------------------------------------

    /** Android 12+ needs BLUETOOTH_ADVERTISE/CONNECT at runtime, and Android 17
     *  gates all local-network sockets behind ACCESS_LOCAL_NETWORK. */
    private fun missingBlePermissions(): List<String> {
        val required = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            required += Manifest.permission.BLUETOOTH_ADVERTISE
            required += Manifest.permission.BLUETOOTH_CONNECT
        }
        if (Build.VERSION.SDK_INT >= 37) {
            required += Manifest.permission.ACCESS_LOCAL_NETWORK
        }
        return required.filter { activity.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    }

    private fun chunkUuid(index: Int): UUID =
        UUID.fromString(String.format("a1e001%02x-0000-1000-8000-00805f9b34fb", index))

    private fun advertiseFailure(errorCode: Int): String = when (errorCode) {
        AdvertiseCallback.ADVERTISE_FAILED_DATA_TOO_LARGE ->
            "BLE advertisement was too large"
        AdvertiseCallback.ADVERTISE_FAILED_TOO_MANY_ADVERTISERS ->
            "another app is already advertising over Bluetooth LE"
        AdvertiseCallback.ADVERTISE_FAILED_ALREADY_STARTED ->
            "Aetherion is already advertising"
        AdvertiseCallback.ADVERTISE_FAILED_FEATURE_UNSUPPORTED ->
            "this phone does not support Bluetooth LE advertising"
        else -> "BLE advertising failed (code $errorCode)"
    }

    @Command
    fun bleAdvertise(invoke: Invoke) {
        val args = invoke.parseArgs(BleAdvertiseArgs::class.java)
        val ret = JSObject()
        try {
            val missing = missingBlePermissions()
            if (missing.isNotEmpty()) {
                activity.requestPermissions(missing.toTypedArray(), BLE_PERMISSION_REQUEST)
                ret.put("error", "Allow Nearby devices / Bluetooth, then tap Advertise again")
                invoke.resolve(ret)
                return
            }

            val manager = activity.applicationContext
                .getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager
            val adapter = manager.adapter ?: throw IllegalStateException("no Bluetooth adapter")
            if (!adapter.isEnabled) throw IllegalStateException("Bluetooth is off")

            val bytes = args.payload.toByteArray(Charsets.UTF_8)
            bleChunks = bytes.toList().chunked(BLE_CHUNK_SIZE).map { it.toByteArray() }
            if (bleChunks.size > 256) throw IllegalStateException("pairing payload is too large")
            val serviceUuid = UUID.fromString(BLE_SERVICE_UUID)

            gattServer?.close()
            gattServer = manager.openGattServer(activity, object : BluetoothGattServerCallback() {
                override fun onCharacteristicReadRequest(
                    device: android.bluetooth.BluetoothDevice,
                    requestId: Int,
                    offset: Int,
                    characteristic: BluetoothGattCharacteristic,
                ) {
                    val chunks = bleChunks
                    val index = (0 until chunks.size).firstOrNull { chunkUuid(it) == characteristic.uuid }
                    val chunk = if (index != null) chunks[index] else ByteArray(0)
                    val value = if (offset < chunk.size) {
                        chunk.copyOfRange(offset, chunk.size)
                    } else {
                        ByteArray(0)
                    }
                    gattServer?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value)
                }
            }) ?: throw IllegalStateException("could not open a BLE server")

            val service = BluetoothGattService(serviceUuid, BluetoothGattService.SERVICE_TYPE_PRIMARY)
            bleChunks.forEachIndexed { index, chunk ->
                service.addCharacteristic(
                    BluetoothGattCharacteristic(
                        chunkUuid(index),
                        BluetoothGattCharacteristic.PROPERTY_READ,
                        BluetoothGattCharacteristic.PERMISSION_READ,
                    )
                )
            }
            if (!gattServer!!.addService(service)) {
                throw IllegalStateException("could not register the BLE pairing service")
            }

            advertiser = adapter.bluetoothLeAdvertiser
                ?: throw IllegalStateException("this phone does not support Bluetooth LE advertising")
            val settings = AdvertiseSettings.Builder()
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
                .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_HIGH)
                .setConnectable(true)
                .build()
            // A 128-bit service UUID already fills most of the 31-byte packet, so
            // the device name is left out; peers match on the service UUID.
            val data = AdvertiseData.Builder()
                .addServiceUuid(ParcelUuid(serviceUuid))
                .build()

            val started = CountDownLatch(1)
            var failure: String? = null
            advertiser?.startAdvertising(settings, data, object : AdvertiseCallback() {
                override fun onStartSuccess(settingsInEffect: AdvertiseSettings?) {
                    started.countDown()
                }

                override fun onStartFailure(errorCode: Int) {
                    failure = advertiseFailure(errorCode)
                    started.countDown()
                }
            })
            started.await(3, TimeUnit.SECONDS)
            failure?.let { throw IllegalStateException(it) }

            ret.put("status", "advertising")
            ret.put("chunks", bleChunks.size)
        } catch (e: Exception) {
            try {
                advertiser?.stopAdvertising(object : AdvertiseCallback() {})
            } catch (_: Exception) {
            }
            advertiser = null
            gattServer?.close()
            gattServer = null
            ret.put("error", e.message ?: "BLE advertise failed")
        }
        invoke.resolve(ret)
    }

    @Command
    fun bleStop(invoke: Invoke) {
        val ret = JSObject()
        try {
            advertiser?.stopAdvertising(object : AdvertiseCallback() {})
            advertiser = null
            gattServer?.close()
            gattServer = null
            bleChunks = emptyList()
            ret.put("status", "stopped")
        } catch (e: Exception) {
            ret.put("error", e.message ?: "BLE stop failed")
        }
        invoke.resolve(ret)
    }

    // ---- text recognition (ML Kit, bundled model, fully on-device) ----------

    @Command
    fun recognizeText(invoke: Invoke) {
        val args = invoke.parseArgs(RecognizeArgs::class.java)
        scope.launch(Dispatchers.IO) {
            val ret = JSObject()
            try {
                val bytes = Base64.decode(args.data, Base64.DEFAULT)
                val bitmap = decodeUpright(bytes) ?: throw IllegalArgumentException("This is not an image Android can read")
                val recognizer = TextRecognition.getClient(TextRecognizerOptions.DEFAULT_OPTIONS)
                try {
                    val result = Tasks.await(recognizer.process(InputImage.fromBitmap(bitmap, 0)), 60, TimeUnit.SECONDS)
                    ret.put("text", result.text)
                } finally {
                    recognizer.close()
                    bitmap.recycle()
                }
            } catch (e: Exception) {
                ret.put("error", e.message ?: "text recognition failed")
            }
            invoke.resolve(ret)
        }
    }

    /** Decode with a size cap, then rotate by the camera's EXIF orientation. */
    private fun decodeUpright(bytes: ByteArray): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / sample > 3200) sample *= 2
        val bitmap = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })
            ?: return null
        val orientation = try {
            ExifInterface(ByteArrayInputStream(bytes)).getAttributeInt(ExifInterface.TAG_ORIENTATION, ExifInterface.ORIENTATION_NORMAL)
        } catch (_: Exception) {
            ExifInterface.ORIENTATION_NORMAL
        }
        val degrees = when (orientation) {
            ExifInterface.ORIENTATION_ROTATE_90 -> 90f
            ExifInterface.ORIENTATION_ROTATE_180 -> 180f
            ExifInterface.ORIENTATION_ROTATE_270 -> 270f
            else -> 0f
        }
        if (degrees == 0f) return bitmap
        return Bitmap.createBitmap(bitmap, 0, 0, bitmap.width, bitmap.height, Matrix().apply { postRotate(degrees) }, true)
    }

    // ---- haptics ---------------------------------------------------------

    /**
     * Routine feedback goes through the system's own haptic effects, so it
     * follows the user's "touch feedback" setting. Alerts use a stronger
     * waveform because they are meant to be noticed.
     */
    // ---- background and notifications ----------------------------------------

    /** Keep this phone's node running with the app in the background. */
    @Command
    fun startBackground(invoke: Invoke) {
        try {
            if (Build.VERSION.SDK_INT >= 33 &&
                activity.checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
            ) {
                activity.requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS), 7101)
            }
            val intent = android.content.Intent(activity, KeepAliveService::class.java)
            if (Build.VERSION.SDK_INT >= 26) activity.startForegroundService(intent) else activity.startService(intent)
            invoke.resolve(JSObject().put("running", true))
        } catch (e: Exception) {
            invoke.reject("could not keep running in the background: ${e.message}")
        }
    }

    @Command
    fun stopBackground(invoke: Invoke) {
        activity.stopService(android.content.Intent(activity, KeepAliveService::class.java))
        invoke.resolve(JSObject().put("running", false))
    }

    /** Show an alert as a notification (sound and vibration on its channel). */
    @Command
    fun notify(invoke: Invoke) {
        val args = invoke.parseArgs(NotifyArgs::class.java)
        try {
            Notifications.alert(activity.applicationContext, args.key, args.title, args.body, args.critical)
            invoke.resolve(JSObject().put("shown", true))
        } catch (e: Exception) {
            invoke.reject("could not show the notification: ${e.message}")
        }
    }

    @Command
    fun cancelNotification(invoke: Invoke) {
        val args = invoke.parseArgs(CancelArgs::class.java)
        Notifications.cancel(activity.applicationContext, args.key)
        invoke.resolve(JSObject().put("cancelled", true))
    }

    @Command
    fun haptic(invoke: Invoke) {
        val args = invoke.parseArgs(HapticArgs::class.java)
        activity.runOnUiThread {
            try {
                val view = activity.window.decorView
                val modern = Build.VERSION.SDK_INT >= 30
                when (args.kind) {
                    "selection", "tick" -> view.performHapticFeedback(
                        if (Build.VERSION.SDK_INT >= 34) HapticFeedbackConstants.SEGMENT_TICK else HapticFeedbackConstants.CLOCK_TICK
                    )
                    "click" -> view.performHapticFeedback(HapticFeedbackConstants.VIRTUAL_KEY)
                    "success" -> view.performHapticFeedback(if (modern) HapticFeedbackConstants.CONFIRM else HapticFeedbackConstants.CONTEXT_CLICK)
                    "error" -> view.performHapticFeedback(if (modern) HapticFeedbackConstants.REJECT else HapticFeedbackConstants.LONG_PRESS)
                    "warning" -> view.performHapticFeedback(HapticFeedbackConstants.LONG_PRESS)
                    "alert" -> vibrate(longArrayOf(0, 40, 90, 40, 90, 80))
                }
            } catch (_: Exception) {
            }
            invoke.resolve(JSObject())
        }
    }

    private fun vibrate(timings: LongArray) {
        val vibrator: Vibrator = if (Build.VERSION.SDK_INT >= 31) {
            (activity.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as VibratorManager).defaultVibrator
        } else {
            @Suppress("DEPRECATION")
            activity.getSystemService(Context.VIBRATOR_SERVICE) as Vibrator
        }
        vibrator.vibrate(VibrationEffect.createWaveform(timings, -1))
    }

    // ---- the phone's own sensors, as a watch source ---------------------------
    //
    // Light, pressure, vibration (movement), and temperature or humidity on
    // the few phones that have them; battery temperature on every phone (it is
    // the phone's own temperature, not the room's).

    private fun sensorType(name: String): Int? = when (name) {
        "light" -> android.hardware.Sensor.TYPE_LIGHT
        "pressure" -> android.hardware.Sensor.TYPE_PRESSURE
        "vibration" -> android.hardware.Sensor.TYPE_ACCELEROMETER
        "ambient_temperature" -> android.hardware.Sensor.TYPE_AMBIENT_TEMPERATURE
        "humidity" -> android.hardware.Sensor.TYPE_RELATIVE_HUMIDITY
        else -> null
    }

    @Command
    fun listSensors(invoke: Invoke) {
        val manager = activity.getSystemService(Context.SENSOR_SERVICE) as android.hardware.SensorManager
        val names = app.tauri.plugin.JSArray()
        for (name in listOf("light", "pressure", "vibration", "ambient_temperature", "humidity")) {
            val type = sensorType(name) ?: continue
            if (manager.getDefaultSensor(type) != null) names.put(name)
        }
        names.put("battery_temperature")
        val ret = JSObject()
        ret.put("sensors", names)
        invoke.resolve(ret)
    }

    @Command
    fun readSensor(invoke: Invoke) {
        val args = invoke.parseArgs(SensorReadArgs::class.java)
        val ret = JSObject()
        try {
            if (args.sensor == "battery_temperature") {
                val status = activity.registerReceiver(null, android.content.IntentFilter(android.content.Intent.ACTION_BATTERY_CHANGED))
                val tenths = status?.getIntExtra(android.os.BatteryManager.EXTRA_TEMPERATURE, Int.MIN_VALUE) ?: Int.MIN_VALUE
                if (tenths == Int.MIN_VALUE) throw IllegalStateException("battery temperature unavailable")
                ret.put("value", tenths / 10.0)
                invoke.resolve(ret)
                return
            }
            val type = sensorType(args.sensor) ?: throw IllegalStateException("unknown sensor ${args.sensor}")
            val manager = activity.getSystemService(Context.SENSOR_SERVICE) as android.hardware.SensorManager
            val sensor = manager.getDefaultSensor(type) ?: throw IllegalStateException("this phone has no ${args.sensor} sensor")
            // Callbacks on their own thread, so waiting here cannot block them.
            val thread = android.os.HandlerThread("inferN-sensor").apply { start() }
            val samples = java.util.Collections.synchronizedList(mutableListOf<FloatArray>())
            val first = CountDownLatch(1)
            val listener = object : android.hardware.SensorEventListener {
                override fun onSensorChanged(event: android.hardware.SensorEvent) {
                    samples.add(event.values.clone())
                    first.countDown()
                }
                override fun onAccuracyChanged(s: android.hardware.Sensor?, accuracy: Int) {}
            }
            manager.registerListener(listener, sensor, android.hardware.SensorManager.SENSOR_DELAY_GAME, android.os.Handler(thread.looper))
            try {
                if (args.sensor == "vibration") {
                    Thread.sleep(2000)
                } else if (!first.await(3, TimeUnit.SECONDS)) {
                    throw IllegalStateException("the ${args.sensor} sensor sent nothing")
                }
            } finally {
                manager.unregisterListener(listener)
                thread.quitSafely()
            }
            val list = synchronized(samples) { samples.toList() }
            if (list.isEmpty()) throw IllegalStateException("the ${args.sensor} sensor sent nothing")
            val value = if (args.sensor == "vibration") {
                // How much the phone shakes: the spread of acceleration magnitude, gravity removed.
                val magnitudes = list.map { kotlin.math.sqrt((it[0] * it[0] + it[1] * it[1] + it[2] * it[2]).toDouble()) }
                val mean = magnitudes.average()
                kotlin.math.sqrt(magnitudes.map { (it - mean) * (it - mean) }.average())
            } else {
                list.last()[0].toDouble()
            }
            ret.put("value", Math.round(value * 100) / 100.0)
        } catch (e: Exception) {
            ret.put("error", e.message ?: "could not read the sensor")
        }
        invoke.resolve(ret)
    }

    // ---- the phone as a Bluetooth thermometer ---------------------------------
    //
    // Broadcasts a BTHome v2 temperature, the open format real thermometers
    // use, so a desktop can be tested (or demoed) without one. Separate from
    // the pairing broadcast.

    private var sensorCallback: AdvertiseCallback? = null

    private fun stopSensor() {
        val callback = sensorCallback ?: return
        try {
            val manager = activity.applicationContext.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager
            manager.adapter?.bluetoothLeAdvertiser?.stopAdvertising(callback)
        } catch (_: Exception) {
        }
        sensorCallback = null
    }

    @Command
    fun bleSensor(invoke: Invoke) {
        val args = invoke.parseArgs(BleSensorArgs::class.java)
        val ret = JSObject()
        stopSensor()
        if (args.payload.isEmpty()) {
            ret.put("status", "stopped")
            invoke.resolve(ret)
            return
        }
        try {
            val missing = missingBlePermissions()
            if (missing.isNotEmpty()) {
                activity.requestPermissions(missing.toTypedArray(), BLE_PERMISSION_REQUEST)
                throw IllegalStateException("Allow Nearby devices / Bluetooth, then try again")
            }
            val manager = activity.applicationContext.getSystemService(Context.BLUETOOTH_SERVICE) as BluetoothManager
            val adapter = manager.adapter ?: throw IllegalStateException("no Bluetooth adapter")
            if (!adapter.isEnabled) throw IllegalStateException("Bluetooth is off")
            val advertiser = adapter.bluetoothLeAdvertiser ?: throw IllegalStateException("this phone cannot advertise over Bluetooth LE")
            val bytes = args.payload.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
            val data = AdvertiseData.Builder()
                .addServiceData(ParcelUuid.fromString("0000fcd2-0000-1000-8000-00805f9b34fb"), bytes)
                .setIncludeDeviceName(false)
                .build()
            val response = AdvertiseData.Builder().setIncludeDeviceName(true).build()
            val settings = AdvertiseSettings.Builder()
                .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
                .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_HIGH)
                .setConnectable(false)
                .build()
            val started = CountDownLatch(1)
            var failure: String? = null
            val callback = object : AdvertiseCallback() {
                override fun onStartSuccess(settingsInEffect: AdvertiseSettings?) {
                    started.countDown()
                }

                override fun onStartFailure(errorCode: Int) {
                    failure = advertiseFailure(errorCode)
                    started.countDown()
                }
            }
            advertiser.startAdvertising(settings, data, response, callback)
            started.await(3, TimeUnit.SECONDS)
            failure?.let { throw IllegalStateException(it) }
            sensorCallback = callback
            ret.put("status", "broadcasting")
        } catch (e: Exception) {
            ret.put("error", e.message ?: "Could not broadcast")
        }
        invoke.resolve(ret)
    }

    // ---- offline hotspot ----------------------------------------------------
    //
    // A local-only hotspot: a Wi-Fi network this phone creates for nearby
    // devices, with no internet behind it. Android picks the name and a fresh
    // password each time. Other devices join it, and the mesh runs over it
    // exactly as over any Wi-Fi; its traffic stays sealed with pairing keys.

    private fun missingHotspotPermissions(): List<String> {
        val required = mutableListOf<String>()
        if (Build.VERSION.SDK_INT >= 33) {
            required += Manifest.permission.NEARBY_WIFI_DEVICES
        } else {
            required += Manifest.permission.ACCESS_FINE_LOCATION
        }
        return required.filter { activity.checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
    }

    private fun hotspotFailure(reason: Int): String = when (reason) {
        WifiManager.LocalOnlyHotspotCallback.ERROR_NO_CHANNEL -> "No free Wi-Fi channel for a hotspot; try again in a moment"
        WifiManager.LocalOnlyHotspotCallback.ERROR_TETHERING_DISALLOWED -> "Hotspots are disallowed on this phone (work profile or carrier policy)"
        WifiManager.LocalOnlyHotspotCallback.ERROR_INCOMPATIBLE_MODE -> "Keep inferN open on screen, and turn off the phone's own hotspot (tethering) if it is on"
        else -> "The hotspot could not start (code $reason)"
    }

    private fun describeHotspot(reservation: WifiManager.LocalOnlyHotspotReservation): JSObject {
        val ret = JSObject()
        var ssid: String? = null
        var passphrase: String? = null
        var security = "wpa2"
        if (Build.VERSION.SDK_INT >= 30) {
            val config = reservation.softApConfiguration
            ssid = if (Build.VERSION.SDK_INT >= 33) {
                config.wifiSsid?.toString()?.removeSurrounding("\"")
            } else {
                @Suppress("DEPRECATION")
                config.ssid
            }
            passphrase = config.passphrase
            security = when (config.securityType) {
                android.net.wifi.SoftApConfiguration.SECURITY_TYPE_OPEN -> "open"
                android.net.wifi.SoftApConfiguration.SECURITY_TYPE_WPA3_SAE -> "wpa3"
                android.net.wifi.SoftApConfiguration.SECURITY_TYPE_WPA3_SAE_TRANSITION -> "wpa2/wpa3"
                else -> "wpa2"
            }
        } else {
            @Suppress("DEPRECATION")
            val config = reservation.wifiConfiguration
            @Suppress("DEPRECATION")
            ssid = config?.SSID
            @Suppress("DEPRECATION")
            passphrase = config?.preSharedKey
        }
        ret.put("status", "on")
        ret.put("ssid", ssid ?: "")
        ret.put("passphrase", passphrase ?: "")
        ret.put("security", security)
        return ret
    }

    @Command
    fun hotspotStart(invoke: Invoke) {
        val missing = missingHotspotPermissions()
        if (missing.isNotEmpty()) {
            activity.requestPermissions(missing.toTypedArray(), BLE_PERMISSION_REQUEST)
            val ret = JSObject()
            ret.put("error", "Allow Nearby Wi-Fi devices, then tap Start again")
            invoke.resolve(ret)
            return
        }
        hotspot?.let {
            invoke.resolve(describeHotspot(it))
            return
        }
        val answered = java.util.concurrent.atomic.AtomicBoolean(false)
        fun answer(ret: JSObject) {
            if (answered.compareAndSet(false, true)) invoke.resolve(ret)
        }
        try {
            val wifi = activity.applicationContext.getSystemService(Context.WIFI_SERVICE) as WifiManager
            wifi.startLocalOnlyHotspot(object : WifiManager.LocalOnlyHotspotCallback() {
                override fun onStarted(reservation: WifiManager.LocalOnlyHotspotReservation) {
                    hotspot = reservation
                    answer(describeHotspot(reservation))
                }

                override fun onStopped() {
                    hotspot = null
                }

                override fun onFailed(reason: Int) {
                    hotspot = null
                    val ret = JSObject()
                    ret.put("error", hotspotFailure(reason))
                    answer(ret)
                }
            }, android.os.Handler(android.os.Looper.getMainLooper()))
        } catch (e: Exception) {
            val ret = JSObject()
            ret.put("error", e.message ?: "The hotspot could not start")
            answer(ret)
        }
    }

    @Command
    fun hotspotStop(invoke: Invoke) {
        try {
            hotspot?.close()
        } catch (_: Exception) {
        }
        hotspot = null
        val ret = JSObject()
        ret.put("status", "off")
        invoke.resolve(ret)
    }

    @Command
    fun hotspotStatus(invoke: Invoke) {
        val current = hotspot
        if (current != null) {
            invoke.resolve(describeHotspot(current))
        } else {
            val ret = JSObject()
            ret.put("status", "off")
            invoke.resolve(ret)
        }
    }

    companion object {
        const val BLE_SERVICE_UUID = "a1e00001-0000-1000-8000-00805f9b34fb"
        const val BLE_CHUNK_SIZE = 20
        const val BLE_PERMISSION_REQUEST = 0x8e11
    }
}
