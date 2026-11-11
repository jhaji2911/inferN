package com.eentropy.aetherion

import android.app.Activity
import android.os.Bundle
import android.util.Base64
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.security.KeyFactory
import java.security.KeyPair
import java.security.KeyPairGenerator
import java.security.Signature
import java.security.spec.PKCS8EncodedKeySpec
import java.security.spec.X509EncodedKeySpec
import kotlin.concurrent.thread

/**
 * Aetherion endpoint: signs a temperature observation and POSTs it to the cell.
 *
 * The Ed25519 keypair is persisted in SharedPreferences so the device's identity
 * survives restarts. The operator enrolls this device once on the server:
 *
 *   curl -X POST http://<host>:8080/enroll -H 'Content-Type: application/json' \
 *     -d '{"device_id":"pixel-9","public_key":"<hex below>","zones":["cold-room-a"],"kinds":[],"status":"Active"}'
 *
 * The signature covers the canonical message (see PROTOCOL.md), not the JSON body.
 */
class MainActivity : Activity() {

    private val deviceId = "pixel-9"
    private lateinit var keyPair: KeyPair

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        keyPair = loadOrCreateKeyPair()

        val info = TextView(this).apply {
            text = "device: $deviceId\npublic_key: ${publicKeyHex()}"
            textSize = 11f
            setTextIsSelectable(true)
        }
        val urlField = EditText(this).apply {
            setText("http://127.0.0.1:8080")
            setSingleLine(true)
        }
        val valueField = EditText(this).apply {
            setText("4.5")
            setSingleLine(true)
        }
        val send = Button(this).apply { text = "Send signed observation" }
        val output = TextView(this).apply { textSize = 12f }

        send.setOnClickListener {
            val url = urlField.text.toString().trim().trimEnd('/')
            val value = valueField.text.toString().toDoubleOrNull() ?: 4.5
            thread {
                val result = sendObservation(url, value)
                runOnUiThread { output.text = result }
            }
        }

        val col = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(48, 48, 48, 48)
        }
        col.addView(TextView(this).apply { text = "Aetherion"; textSize = 20f })
        col.addView(info)
        col.addView(TextView(this).apply { text = "Server URL:" })
        col.addView(urlField)
        col.addView(TextView(this).apply { text = "Temperature (°C):" })
        col.addView(valueField)
        col.addView(send)
        col.addView(output)

        setContentView(ScrollView(this).apply { addView(col) })
    }

    private fun loadOrCreateKeyPair(): KeyPair {
        val prefs = getSharedPreferences("aetherion", MODE_PRIVATE)
        val spki = prefs.getString("public_spki", null)
        val pkcs8 = prefs.getString("private_pkcs8", null)
        if (spki != null && pkcs8 != null) {
            try {
                val kf = KeyFactory.getInstance("Ed25519")
                val pub = kf.generatePublic(X509EncodedKeySpec(Base64.decode(spki, Base64.NO_WRAP)))
                val priv = kf.generatePrivate(PKCS8EncodedKeySpec(Base64.decode(pkcs8, Base64.NO_WRAP)))
                return KeyPair(pub, priv)
            } catch (_: Exception) {
                // fall through and regenerate
            }
        }
        val kp = KeyPairGenerator.getInstance("Ed25519")
            .apply { initialize(255) }
            .generateKeyPair()
        prefs.edit()
            .putString("public_spki", Base64.encodeToString(kp.public.encoded, Base64.NO_WRAP))
            .putString("private_pkcs8", Base64.encodeToString(kp.private.encoded, Base64.NO_WRAP))
            .apply()
        return kp
    }

    private fun publicKeyHex(): String {
        // Ed25519 SPKI (X.509) encoding = fixed 12-byte prefix + 32-byte raw key.
        val encoded = keyPair.public.encoded
        val raw = encoded.copyOfRange(encoded.size - 32, encoded.size)
        return hex(raw)
    }

    private fun sendObservation(baseUrl: String, value: Double): String {
        val zone = "cold-room-a"
        val kind = "temperature"
        val confidence = 0.9
        val privacy = "Sensitive"
        val modelVersion = "aetherion-android-v1"
        val ts = System.currentTimeMillis()

        // Canonical message — must byte-match the Rust Observation::canonical_message.
        val canonical = "$deviceId\n$ts\n$zone\n$kind\n$value\n$confidence\n$privacy\n$modelVersion"

        val sig = Signature.getInstance("Ed25519")
        sig.initSign(keyPair.private)
        sig.update(canonical.toByteArray(Charsets.UTF_8))
        val signature = sig.sign()

        val observation = JSONObject().apply {
            put("device_id", deviceId)
            put("timestamp_unix_ms", ts)
            put("zone", zone)
            put("kind", kind)
            put("value", value)
            put("confidence", confidence)
            put("privacy", privacy)
            put("model_version", modelVersion)
        }
        val body = JSONObject().apply {
            put("observation", observation)
            put("public_key", publicKeyHex())
            put("signature", hex(signature))
        }.toString()

        return try {
            val conn = URL("$baseUrl/ingest").openConnection() as HttpURLConnection
            conn.requestMethod = "POST"
            conn.setRequestProperty("Content-Type", "application/json")
            conn.connectTimeout = 5000
            conn.readTimeout = 5000
            conn.doOutput = true
            conn.outputStream.use { it.write(body.toByteArray(Charsets.UTF_8)) }
            val code = conn.responseCode
            val text = (if (code in 200..299) conn.inputStream else conn.errorStream)
                ?.bufferedReader()?.use { it.readText() } ?: ""
            "HTTP $code\n$text"
        } catch (e: Exception) {
            "error: ${e.message}"
        }
    }

    private fun hex(bytes: ByteArray): String =
        bytes.joinToString("") { "%02x".format(it.toInt() and 0xff) }
}
