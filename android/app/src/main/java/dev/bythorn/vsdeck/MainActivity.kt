package dev.bythorn.vsdeck

import android.annotation.SuppressLint
import android.app.Activity
import android.content.Context
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.webkit.ValueCallback
import android.webkit.WebChromeClient
import android.webkit.WebResourceError
import android.webkit.WebResourceRequest
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.Button
import android.widget.LinearLayout
import android.widget.TextView
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions
import com.google.mlkit.vision.codescanner.GmsBarcodeScanning
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.SocketTimeoutException
import java.net.URL
import kotlin.concurrent.thread

/**
 * Pair once by scanning the PC's QR code, then this app is the controller forever.
 * The controller itself is the same page the PC serves to phone browsers, shown in a WebView.
 * If the PC's address changes, a UDP broadcast finds it again and the token proves it is ours.
 */
class MainActivity : Activity() {
    private val prefs by lazy { getSharedPreferences("pairing", Context.MODE_PRIVATE) }
    private var web: WebView? = null
    private var fileCallback: ValueCallback<Array<Uri>>? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.statusBarColor = PAPER
        window.navigationBarColor = PAPER
        if (prefs.getString("token", null) == null) showPair(null) else connect()
    }

    // ---------- pairing ----------

    private fun scan() {
        val options = GmsBarcodeScannerOptions.Builder().setBarcodeFormats(Barcode.FORMAT_QR_CODE).build()
        GmsBarcodeScanning.getClient(this, options).startScan()
            .addOnSuccessListener { code ->
                val uri = Uri.parse(code.rawValue ?: "")
                val token = uri.getQueryParameter("t")
                val host = uri.host
                if (uri.scheme == "http" && token != null && host != null) {
                    val port = if (uri.port > 0) uri.port else 80
                    prefs.edit().putString("token", token).putString("host", "$host:$port").apply()
                    connect()
                } else {
                    showPair(getString(R.string.bad_code))
                }
            }
            .addOnFailureListener { showPair(it.localizedMessage) }
    }

    // ---------- finding the PC ----------

    private fun connect() {
        showMessage(getString(R.string.searching), null, false)
        val token = prefs.getString("token", null) ?: return showPair(null)
        thread {
            val last = prefs.getString("host", null)
            val host = if (last != null && ping(last, token)) last else discover(token)
            runOnUiThread {
                if (host != null) {
                    prefs.edit().putString("host", host).apply()
                    showController(host, token)
                } else {
                    showMessage(getString(R.string.lost_title), getString(R.string.lost_body), true)
                }
            }
        }
    }

    /** True when a Virtual Stream Deck at [host] accepts our token. */
    private fun ping(host: String, token: String): Boolean = try {
        val c = URL("http://$host/api/ping?t=" + Uri.encode(token)).openConnection() as HttpURLConnection
        c.connectTimeout = 1500
        c.readTimeout = 1500
        val ok = c.responseCode == 200
        c.disconnect()
        ok
    } catch (e: Exception) {
        false
    }

    /** Broadcast "VSD?" on the LAN; every PC running the app answers "VSD! <port>". Keep the one that knows our token. */
    private fun discover(token: String): String? {
        val found = mutableListOf<String>()
        try {
            DatagramSocket().use { s ->
                s.broadcast = true
                s.soTimeout = 1200
                val ask = "VSD?".toByteArray()
                repeat(2) { s.send(DatagramPacket(ask, ask.size, InetAddress.getByName("255.255.255.255"), 4849)) }
                val buf = ByteArray(64)
                while (true) {
                    val p = DatagramPacket(buf, buf.size)
                    try {
                        s.receive(p)
                    } catch (e: SocketTimeoutException) {
                        break
                    }
                    val reply = String(p.data, 0, p.length)
                    if (reply.startsWith("VSD! ")) {
                        val host = "${p.address.hostAddress}:${reply.substring(5).trim()}"
                        if (host !in found) found.add(host)
                    }
                }
            }
        } catch (e: Exception) {
            return null
        }
        return found.firstOrNull { ping(it, token) }
    }

    // ---------- screens ----------

    @SuppressLint("SetJavaScriptEnabled")
    private fun showController(host: String, token: String) {
        val w = WebView(this)
        w.setBackgroundColor(PAPER)
        w.settings.javaScriptEnabled = true
        w.settings.domStorageEnabled = true
        w.webViewClient = object : WebViewClient() {
            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                // The PC went away or moved: look for it again.
                if (request.isForMainFrame) connect()
            }
        }
        w.webChromeClient = object : WebChromeClient() {
            // "Upload" on the page: hand Android's file picker result back to the page.
            override fun onShowFileChooser(view: WebView, cb: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                fileCallback?.onReceiveValue(null)
                fileCallback = cb
                return try {
                    startActivityForResult(params.createIntent(), PICK_FILES)
                    true
                } catch (e: Exception) {
                    fileCallback = null
                    false
                }
            }
        }
        w.loadUrl("http://$host/?t=" + Uri.encode(token))
        web?.destroy()
        web = w
        setScreen(w)
    }

    @Deprecated("Activity result API needs AndroidX; plain Activity keeps the APK tiny.")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: android.content.Intent?) {
        if (requestCode == PICK_FILES) {
            fileCallback?.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(resultCode, data))
            fileCallback = null
        } else {
            super.onActivityResult(requestCode, resultCode, data)
        }
    }

    private fun showPair(error: String?) {
        val col = column()
        col.addView(text(getString(R.string.pair_title), 26f, INK, true))
        col.addView(text(getString(R.string.pair_body), 16f, MUTED, false))
        if (error != null) col.addView(text(error, 15f, ERROR, false))
        col.addView(button(getString(R.string.scan), true) { scan() })
        col.addView(text(getString(R.string.credit), 12f, MUTED, false))
        setScreen(col)
    }

    private fun showMessage(title: String, body: String?, actions: Boolean) {
        web?.destroy()
        web = null
        val col = column()
        col.addView(text(title, 24f, INK, true))
        if (body != null) col.addView(text(body, 16f, MUTED, false))
        if (actions) {
            col.addView(button(getString(R.string.retry), true) { connect() })
            col.addView(button(getString(R.string.repair), false) {
                prefs.edit().clear().apply()
                scan()
            })
        }
        setScreen(col)
    }

    /**
     * Android 15 draws apps edge to edge, under the clock and the gesture bar.
     * Pad the screen by the system bars so the page header never sits under the status bar.
     */
    private fun setScreen(content: View) {
        val frame = android.widget.FrameLayout(this)
        frame.setBackgroundColor(PAPER)
        frame.addView(content)
        frame.setOnApplyWindowInsetsListener { v, insets ->
            if (android.os.Build.VERSION.SDK_INT >= 30) {
                val b = insets.getInsets(android.view.WindowInsets.Type.systemBars() or android.view.WindowInsets.Type.displayCutout())
                v.setPadding(b.left, b.top, b.right, b.bottom)
            } else {
                @Suppress("DEPRECATION")
                v.setPadding(insets.systemWindowInsetLeft, insets.systemWindowInsetTop, insets.systemWindowInsetRight, insets.systemWindowInsetBottom)
            }
            insets
        }
        setContentView(frame)
        frame.requestApplyInsets()
    }

    private fun column() = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        gravity = Gravity.CENTER
        setBackgroundColor(PAPER)
        val p = dp(32)
        setPadding(p, p, p, p)
    }

    private fun text(s: String, size: Float, color: Int, title: Boolean) = TextView(this).apply {
        text = s
        textSize = size
        setTextColor(color)
        gravity = Gravity.CENTER
        if (title) typeface = Typeface.create("sans-serif-light", Typeface.NORMAL)
        setPadding(0, dp(8), 0, dp(8))
    }

    private fun button(label: String, primary: Boolean, onClick: () -> Unit) = Button(this).apply {
        text = label
        isAllCaps = false
        textSize = 16f
        setTextColor(if (primary) ACCENT_INK else INK)
        background = GradientDrawable().apply {
            cornerRadius = dp(28).toFloat()
            setColor(if (primary) ACCENT else WELL)
            if (!primary) setStroke(dp(1), RULE)
        }
        minHeight = dp(52)
        setPadding(dp(28), 0, dp(28), 0)
        setOnClickListener { onClick() }
        layoutParams = LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT).apply {
            topMargin = dp(16)
        }
    }

    private fun dp(v: Int) = (v * resources.displayMetrics.density).toInt()

    @Deprecated("Back closes the app, the controller has no history worth walking.")
    override fun onBackPressed() {
        finish()
    }

    override fun onDestroy() {
        web?.destroy()
        super.onDestroy()
    }

    private companion object {
        const val PICK_FILES = 7
        val PAPER = Color.rgb(8, 11, 20)
        val WELL = Color.rgb(3, 5, 11)
        val RULE = Color.rgb(34, 40, 55)
        val INK = Color.rgb(237, 233, 225)
        val MUTED = Color.rgb(160, 168, 186)
        val ACCENT = Color.rgb(240, 189, 130)
        val ACCENT_INK = Color.rgb(40, 30, 20)
        val ERROR = Color.rgb(214, 72, 60)
    }
}
