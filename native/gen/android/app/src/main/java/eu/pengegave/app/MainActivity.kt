package eu.pengegave.app

import android.os.Bundle
import androidx.activity.enableEdgeToEdge

class MainActivity : TauriActivity() {
  override fun onCreate(savedInstanceState: Bundle?) {
    // Before the WebView loads /app: tells the web client to send "Slå på varsler" to
    // /app/varsler, which the shell catches (src/lib.rs), instead of trying Web Push.
    Push.cookie("app", "android")
    enableEdgeToEdge()
    super.onCreate(savedInstanceState)
  }
}
