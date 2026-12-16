package eu.pengegave.app

import android.Manifest
import android.app.Activity
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.webkit.CookieManager
import android.webkit.WebView
import androidx.core.app.NotificationCompat
import androidx.core.app.NotificationManagerCompat
import androidx.core.view.WindowCompat
import app.tauri.annotation.Command
import app.tauri.annotation.Permission
import app.tauri.annotation.PermissionCallback
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.JSObject
import app.tauri.plugin.Plugin
import com.google.firebase.FirebaseApp
import com.google.firebase.messaging.FirebaseMessaging
import com.google.firebase.messaging.FirebaseMessagingService
import com.google.firebase.messaging.RemoteMessage

/** FCM for the giver app. The token reaches the server as the `fcm` cookie, which it reads
 *  with the device cookie on the next request; a push carries only `gift_id`. */
object Push {
    const val BASE = "https://pengegave.eu"
    const val CHANNEL = "gaver"
    const val EXTRA = "gift_id"

    /** A cookie for our site in the WebView's store, kept for a year and set again on launch. */
    fun cookie(name: String, value: String) {
        CookieManager.getInstance().apply {
            setCookie(BASE, "$name=$value; Path=/; Secure; Max-Age=31536000")
            flush()
        }
    }

    /** Gift ids are UUIDs; anything else in a payload or intent is ignored. */
    fun giftUrl(id: String?): String? =
        id?.takeIf { it.isNotEmpty() && it.length <= 64 && it.all { c -> c in '0'..'9' || c in 'a'..'f' || c in 'A'..'F' || c == '-' } }
            ?.let { "$BASE/app/gave/$it" }

    fun channel(ctx: Context) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val ch = NotificationChannel(CHANNEL, "Åpnede gaver", NotificationManager.IMPORTANCE_HIGH)
            ch.description = "Når noen åpner en gave du har gitt"
            ctx.getSystemService(NotificationManager::class.java).createNotificationChannel(ch)
        }
    }

    /** Without google-services.json there is no Firebase, and the app runs without push. */
    fun configured(ctx: Context) = FirebaseApp.getApps(ctx).isNotEmpty()

    /** Fetches the token and puts it in the cookie; `then` runs on the main thread after. */
    fun register(ctx: Context, then: () -> Unit = {}) {
        if (!configured(ctx)) return
        FirebaseMessaging.getInstance().token.addOnSuccessListener { token ->
            cookie("fcm", token)
            then()
        }
    }
}

@TauriPlugin(
    permissions = [Permission(strings = [Manifest.permission.POST_NOTIFICATIONS], alias = "notifications")]
)
class PushPlugin(private val activity: Activity) : Plugin(activity) {
    private var webView: WebView? = null
    private val prefs = activity.getSharedPreferences("push", Context.MODE_PRIVATE)

    override fun load(webView: WebView) {
        this.webView = webView
        Push.channel(activity)
        if (allowed()) Push.register(activity) // tokens can change; refresh every launch
    }

    /** A tapped push while the app runs. */
    override fun onNewIntent(intent: Intent) {
        val webView = webView ?: return // not up yet: `pending` takes it from activity.intent
        take(intent)?.let { webView.loadUrl(it) }
    }

    /** A tapped push that launched the app: the shell asks once its window is up, or its
     *  first load of /app would replace ours. */
    @Command
    fun pending(invoke: Invoke) {
        invoke.resolve(JSObject().put("url", take(activity.intent)))
    }

    private fun take(intent: Intent?): String? {
        val url = Push.giftUrl(intent?.getStringExtra(Push.EXTRA)) ?: return null
        intent?.removeExtra(Push.EXTRA)
        return url
    }

    private fun allowed() = NotificationManagerCompat.from(activity).areNotificationsEnabled()

    /** Android 13+ asks at runtime; before that notifications are on unless turned off. */
    private fun canAsk() = Build.VERSION.SDK_INT >= 33 && !prefs.getBoolean("asked", false)

    /** "Slå på varsler": ask, or open the app's notification settings if asked before. */
    @Command
    fun ask(invoke: Invoke) {
        when {
            allowed() -> {
                registerAndReload()
                invoke.resolve()
            }
            canAsk() -> request(invoke)
            else -> {
                activity.startActivity(
                    Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS)
                        .putExtra(Settings.EXTRA_APP_PACKAGE, activity.packageName)
                )
                invoke.resolve()
            }
        }
    }

    /** The page under the edge-to-edge status bar is dark: light clock and icons (src/lib.rs). */
    @Command
    fun statusBar(invoke: Invoke) {
        val dark = invoke.getArgs().getBoolean("dark", false)
        activity.runOnUiThread {
            WindowCompat.getInsetsController(activity.window, activity.window.decorView)
                .isAppearanceLightStatusBars = !dark
        }
        invoke.resolve()
    }

    /** Like [ask], but only while Android has never asked: no settings detour, no repeat. */
    @Command
    fun askOnce(invoke: Invoke) {
        if (!allowed() && canAsk()) request(invoke) else invoke.resolve()
    }

    private fun request(invoke: Invoke) {
        prefs.edit().putBoolean("asked", true).apply()
        requestPermissionForAlias("notifications", invoke, "asked")
    }

    @PermissionCallback
    fun asked(invoke: Invoke) {
        if (allowed()) registerAndReload()
        invoke.resolve()
    }

    /** Reload the page the user is on, so it sees the new cookie (the button goes away). */
    private fun registerAndReload() = Push.register(activity) { webView?.reload() }
}

/** Android shows pushes itself while the app is in the background; this covers the
 *  foreground and token changes. */
class PushService : FirebaseMessagingService() {
    // Firebase makes a token before the user allows notifications; the cookie tells the web
    // client push is on, so set it only once it is (else Push.register does).
    override fun onNewToken(token: String) {
        if (NotificationManagerCompat.from(this).areNotificationsEnabled()) Push.cookie("fcm", token)
    }

    override fun onMessageReceived(message: RemoteMessage) {
        val id = message.data[Push.EXTRA] ?: return
        Push.giftUrl(id) ?: return
        val tap = PendingIntent.getActivity(
            this, id.hashCode(),
            Intent(this, MainActivity::class.java).putExtra(Push.EXTRA, id)
                .addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        Push.channel(this)
        val n = NotificationCompat.Builder(this, Push.CHANNEL)
            .setSmallIcon(R.drawable.ic_notification)
            .setColor(0xFF0F5C45.toInt())
            .setContentTitle(message.notification?.title ?: "Gaven din er åpnet")
            .setContentText(message.notification?.body ?: "Trykk for å sende pengene.")
            .setContentIntent(tap)
            .setAutoCancel(true)
            .setPriority(NotificationCompat.PRIORITY_HIGH)
            .build()
        if (NotificationManagerCompat.from(this).areNotificationsEnabled()) {
            try {
                NotificationManagerCompat.from(this).notify(id, 0, n)
            } catch (_: SecurityException) {
            }
        }
    }
}
