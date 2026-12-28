# Changed copies of other projects

`wui` is the toolkit that draws the window of EffectCore, from commit `38647461a4d58220f12a4e559fe49fc76c458354` of WUI,
without its gallery and website. Two things differ from the original:

- It asks Windows whether there is room for a frame instead of waiting for it in the thread of the window. Without this,
  a busy graphics card could stop the window for up to a second.
- The picture stays sharp in a window that is not maximized. Without this, Windows squeezes one row too many into it.

The license is Apache-2.0, see [LICENSE](wui/LICENSE) and [NOTICE](wui/NOTICE).
