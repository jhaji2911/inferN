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
import com.google.mlkit.genai.prompt.Generation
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

    companion object {
        const val BLE_SERVICE_UUID = "a1e00001-0000-1000-8000-00805f9b34fb"
        const val BLE_CHUNK_SIZE = 20
        const val BLE_PERMISSION_REQUEST = 0x8e11
    }
}
