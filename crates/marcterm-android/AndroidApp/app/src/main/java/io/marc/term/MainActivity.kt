package io.marc.term

import android.app.NativeActivity
import android.os.Bundle
import android.view.SurfaceView
import android.view.View
import android.view.ViewGroup
import android.view.WindowInsets
import android.view.WindowInsetsAnimation
import android.view.WindowManager

class MainActivity : NativeActivity() {
    @Volatile
    private var keyboardHeight = 0

    fun terminalKeyboardHeight(): Int = keyboardHeight

    private fun updateKeyboardInsets(insets: WindowInsets) {
        keyboardHeight = insets.getInsets(WindowInsets.Type.ime()).bottom
    }

    private fun findNativeSurfaceView(view: View): View? {
        if (view is SurfaceView) return view
        if (view is ViewGroup) {
            for (i in 0 until view.childCount) {
                val found = findNativeSurfaceView(view.getChildAt(i))
                if (found != null) return found
            }
        }
        return null
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING)
        window.decorView.setOnApplyWindowInsetsListener { _, insets ->
            updateKeyboardInsets(insets)
            insets
        }
        window.decorView.setWindowInsetsAnimationCallback(object : WindowInsetsAnimation.Callback(WindowInsetsAnimation.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE) {
            override fun onProgress(insets: WindowInsets, runningAnimations: MutableList<WindowInsetsAnimation>): WindowInsets {
                updateKeyboardInsets(insets)
                return insets
            }
        })
        window.decorView.requestApplyInsets()
        window.decorView.post {
            findNativeSurfaceView(window.decorView)?.apply {
                isFocusable = true
                isFocusableInTouchMode = true
                requestFocus()
            }
        }
    }
}
