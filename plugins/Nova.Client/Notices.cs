using System.Collections.Generic;
using UnityEngine;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // What the server tells the player (proto/nova_control.proto, Notice).
  public sealed partial class NovaClient {
    // Every notice of this KSP, for the test hooks.
    readonly List<object> notices = new List<object>();
    // Those not yet on the screen, in order.
    readonly List<P.Notice> unshown = new List<P.Notice>();
    // What the dialog up now holds, and the dialog: a notice that comes
    // before the player has closed it is added to it.
    string unread;
    PopupDialog noticeDialog;

    void OnNotice(P.Notice notice) {
      Log.Info("notice: " + notice.Text);
      notices.Add(new Dictionary<string, object> { ["text"] = notice.Text, ["ut"] = HighLogic.LoadedSceneHasPlanetarium ? Planetarium.GetUniversalTime() : 0.0, ["scene"] = HighLogic.LoadedScene.ToString() });
      unshown.Add(notice);
    }

    // From Update. A scene on its way out takes its messages with it, and
    // the main menu shows none: what comes then waits for the next scene of
    // a game. A dialog needs only a scene that stays: the news that a game
    // was not saved as it was left for the main menu is shown there.
    void ShowNotices() {
      if (unshown.Count == 0 || sceneLoading || enteringGame || (desired != null && !desiredApplied)) return;
      bool inGame = HighLogic.LoadedSceneIsGame && ScreenMessages.Instance != null;
      bool dialogs = (inGame || HighLogic.LoadedScene == GameScenes.MAINMENU) && HighLogic.UISkin != null;
      foreach (P.Notice notice in unshown.ToArray()) {
        if (notice.MustRead ? !dialogs : !inGame) continue;
        unshown.Remove(notice);
        if (notice.MustRead) ShowNoticeDialog(notice.Text);
        else ScreenMessages.PostScreenMessage(notice.Text, 8f, ScreenMessageStyle.UPPER_CENTER);
      }
    }

    // Not modal: a modal dialog of stock's locks the UI (UI_DIALOGS) while
    // it is up. This one takes no input lock and does not pause the game,
    // and it outlives the scene: it goes when the player closes it.
    void ShowNoticeDialog(string text) {
      unread = noticeDialog != null ? unread + "\n\n" + text : text;
      // Stock closes the one of the same name.
      noticeDialog = PopupDialog.SpawnPopupDialog(new Vector2(0.5f, 0.5f), new Vector2(0.5f, 0.5f), "NovaNotice", "Nova", unread, "OK", true, HighLogic.UISkin, isModal: false);
    }
  }
}
