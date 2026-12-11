package eu.pengegave.app

import android.content.Intent
import android.os.Bundle
import android.webkit.CookieManager
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Before the WebView loads /app: tells the web client to send "Slå på varsler" to
    // /app/varsler, which the shell catches (src/lib.rs), instead of trying Web Push.
    Push.cookie("app", "android")
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }

  override fun onPause() {
    super.onPause()
    // The WebView writes cookies to disk only every ~30 s; if Android kills the app in the
    // background before that, a new device loses its pg_enhet cookie and with it its gifts.
    CookieManager.getInstance().flush()
  }

  override fun onNewIntent(intent: Intent) {
    // A killed app whose task Android kept is recreated with its old intent, and a tapped push
    // arrives here before the WebView exists; keep it where PushPlugin.pending looks.
    setIntent(intent)
    super.onNewIntent(intent)
  }
}
