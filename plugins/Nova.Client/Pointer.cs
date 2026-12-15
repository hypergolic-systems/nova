using System;
using System.Collections.Generic;
using System.Globalization;
using System.Text;
using KSP.UI.Screens;
using KSP.UI.Screens.Mapview;
using UnityEngine;
using UnityEngine.UI;

namespace Nova.Client {

  // Which vessel the player is pointing at in KSP's own UI: the hovered
  // vessel (a map icon, or a row of the tracking station's list) and the
  // selected one, by the server's vessel id. Nova's UI draws nothing from it
  // at present; it is kept for a vessel view over stock's own.
  //
  // The shape is the `NovaVesselPointer` topic's, described in full in
  // plugins/Nova.Client.Dragonglass/VesselPointerTopic.cs, positional JSON
  //     [hovered, selected, keepOut]
  //     hovered  [vessel, source, x, y, w, h] | null    source 0 map icon, 1 list row
  // with the anchor taken once, when the hover starts, in CSS pixels from
  // the top left. Event-driven: Changed is raised when the hovered vessel,
  // the selection or the keep-out rectangles change, and never per frame.
  //
  // Where it comes from: four postfixes on stock's own hover handlers
  // (Patches.cs, group E) and a look at the selection once a frame, which
  // costs nothing while it does not change. Published here as statics, as
  // UiHandoff is; plugins/Nova.Client.Dragonglass puts it on the Dragonglass
  // topic when Dragonglass is installed.
  public static class Pointer {
    public struct Rect {
      public float X, Y, W, H;
    }

    // 0 for none.
    public static uint Hovered { get; private set; }
    // 0: a map icon. 1: a row of the tracking station's list.
    public static int Source { get; private set; }
    public static Rect Anchor { get; private set; }
    public static uint Selected { get; private set; }
    public static List<Rect> KeepOut { get; private set; } = new List<Rect>();
    // How many times any of it has changed.
    public static int Revision { get; private set; }
    // Unity screen pixels per CSS pixel of the overlay's page.
    public static float PixelRatio = 1f;
    // Raised on the main thread after a change.
    public static event Action Changed;

    static GameScenes scene = GameScenes.LOADING;
    static bool mapOpen;
    static string keepOutKey = "";

    static bool Showing =>
      HighLogic.LoadedScene == GameScenes.TRACKSTATION || HighLogic.LoadedScene == GameScenes.FLIGHT && MapView.MapIsEnabled;

    static void Raise() {
      Revision++;
      try {
        Changed?.Invoke();
      } catch (Exception e) {
        Log.Warn("a listener for the vessel pointer failed: " + e.Message);
      }
    }

    // A rectangle of Unity screen pixels (origin bottom left) as CSS pixels
    // (origin top left).
    static Rect Css(float xMin, float yMin, float width, float height) {
      float r = PixelRatio > 0 ? PixelRatio : 1f;
      return new Rect { X = xMin / r, Y = (Screen.height - yMin - height) / r, W = width / r, H = height / r };
    }

    static Rect Css(RectTransform t) {
      if (t == null) return default(Rect);
      var corners = new Vector3[4];
      t.GetWorldCorners(corners);
      Canvas canvas = t.GetComponentInParent<Canvas>();
      Camera camera = canvas != null && canvas.renderMode != RenderMode.ScreenSpaceOverlay ? canvas.worldCamera : null;
      float xMin = float.MaxValue, yMin = float.MaxValue, xMax = float.MinValue, yMax = float.MinValue;
      foreach (Vector3 corner in corners) {
        Vector2 p = RectTransformUtility.WorldToScreenPoint(camera, corner);
        xMin = Mathf.Min(xMin, p.x); yMin = Mathf.Min(yMin, p.y);
        xMax = Mathf.Max(xMax, p.x); yMax = Mathf.Max(yMax, p.y);
      }
      return Css(xMin, yMin, xMax - xMin, yMax - yMin);
    }

    // The part of `rect` inside `clip`.
    static Rect Clip(Rect rect, Rect clip) {
      float x0 = Mathf.Max(rect.X, clip.X), y0 = Mathf.Max(rect.Y, clip.Y);
      float x1 = Mathf.Min(rect.X + rect.W, clip.X + clip.W), y1 = Mathf.Min(rect.Y + rect.H, clip.Y + clip.H);
      return x1 > x0 && y1 > y0 ? new Rect { X = x0, Y = y0, W = x1 - x0, H = y1 - y0 } : rect;
    }

    // The server's id of a vessel in the scene; 0 for anything the server
    // does not own.
    static uint IdOf(Vessel vessel) {
      NovaClient nova = NovaClient.Instance;
      return nova != null && nova.Active && vessel != null && nova.Knows(vessel) ? vessel.persistentId : 0;
    }

    // ---- From stock's hover handlers (Patches.cs) --------------------------

    internal static void EnterMapNode(MapNode node) {
      Vessel vessel = node != null && node.mapObject != null && node.mapObject.type == MapObject.ObjectType.Vessel ? node.mapObject.vessel : null;
      uint id = IdOf(vessel);
      if (id == 0 || !Showing) return;
      // The cursor, as a rectangle with no size: the icon and its caption
      // are stock's to place, and the UI allows for them.
      Vector3 mouse = Input.mousePosition;
      Hover(id, 0, Css(mouse.x, mouse.y, 0f, 0f));
    }

    internal static void ExitMapNode(MapNode node) {
      Vessel vessel = node != null && node.mapObject != null && node.mapObject.type == MapObject.ObjectType.Vessel ? node.mapObject.vessel : null;
      if (vessel != null && Source == 0 && Hovered == vessel.persistentId) Unhover();
    }

    internal static void EnterListRow(TrackingStationWidget row) {
      uint id = IdOf(row != null ? row.vessel : null);
      if (id == 0 || !Showing) return;
      Rect rect = Css(row.transform as RectTransform);
      ScrollRect scroll = row.GetComponentInParent<ScrollRect>();
      if (scroll != null) rect = Clip(rect, Css(scroll.viewport != null ? scroll.viewport : scroll.transform as RectTransform));
      Hover(id, 1, rect);
    }

    internal static void ExitListRow(TrackingStationWidget row) {
      Vessel vessel = row != null ? row.vessel : null;
      if (vessel != null && Source == 1 && Hovered == vessel.persistentId) Unhover();
    }

    // For the harness, which has no mouse: as if the pointer had entered
    // the vessel's map icon or list row.
    internal static void Hover(uint id, int source, Rect anchor) {
      if (Hovered == id && Source == source) return;
      Hovered = id;
      Source = source;
      Anchor = anchor;
      Raise();
    }

    internal static void Unhover() {
      if (Hovered == 0) return;
      Hovered = 0;
      Source = 0;
      Anchor = default(Rect);
      Raise();
    }

    // ---- Once a frame: the selection, and leaving ---------------------------

    internal static void Watch(NovaClient nova) {
      bool showing = Showing && nova.Active;
      bool map = HighLogic.LoadedScene == GameScenes.FLIGHT && MapView.MapIsEnabled;
      if (HighLogic.LoadedScene != scene || map != mapOpen) {
        scene = HighLogic.LoadedScene;
        mapOpen = map;
        keepOutKey = "";
        if (!showing) {
          // Leaving the scene, or closing the map: nothing is pointed at.
          if (Hovered != 0 || Selected != 0 || KeepOut.Count != 0) {
            Hovered = 0;
            Source = 0;
            Anchor = default(Rect);
            Selected = 0;
            KeepOut = new List<Rect>();
            Raise();
          }
          return;
        }
      }
      if (!showing) return;
      // A hovered vessel that has gone (torn down, destroyed) is not hovered.
      if (Hovered != 0 && !Exists(nova, Hovered)) Unhover();

      uint selected = 0;
      if (HighLogic.LoadedScene == GameScenes.TRACKSTATION) {
        if (SpaceTracking.Instance != null) selected = IdOf(SpaceTracking.Instance.SelectedVessel);
      } else if (FlightGlobals.fetch != null && FlightGlobals.fetch.VesselTarget != null) {
        selected = IdOf(FlightGlobals.fetch.VesselTarget.GetVessel());
      }
      bool changed = false;
      if (selected != Selected) {
        Selected = selected;
        changed = true;
      }
      string key = Screen.width + "x" + Screen.height + "@" + GameSettings.UI_SCALE.ToString("R", CultureInfo.InvariantCulture) + "/" + HighLogic.LoadedScene;
      if (key != keepOutKey && (HighLogic.LoadedScene != GameScenes.TRACKSTATION || SpaceTracking.Instance != null)) {
        keepOutKey = key;
        KeepOut = StockChrome();
        changed = true;
      }
      if (changed) Raise();
    }

    static bool Exists(NovaClient nova, uint id) =>
      FlightGlobals.FindVessel(id, out Vessel vessel) && vessel != null && vessel.state != Vessel.State.DEAD && nova.Knows(vessel);

    // The stock widgets a card must not cover. In the tracking station: the
    // vessel list's panel and the buttons. In the flight map view nothing is
    // listed yet.
    static List<Rect> StockChrome() {
      var list = new List<Rect>();
      SpaceTracking station = HighLogic.LoadedScene == GameScenes.TRACKSTATION ? SpaceTracking.Instance : null;
      if (station == null) return list;
      void Add(Component c) {
        if (c == null) return;
        Rect r = Css(c.transform as RectTransform);
        if (r.W > 0 && r.H > 0) list.Add(r);
      }
      if (station.listContainer != null) {
        ScrollRect scroll = station.listContainer.GetComponentInParent<ScrollRect>();
        // The panel the list scrolls in, with its tabs and filter row.
        Add(scroll != null && scroll.transform.parent != null ? scroll.transform.parent : station.listContainer);
      }
      Add(station.FlyButton);
      Add(station.DeleteButton);
      Add(station.RecoverButton);
      Add(station.TrackButton);
      Add(station.LeaveBtn);
      return list;
    }

    // ---- The wire --------------------------------------------------------------

    static string Num(float v) => Math.Round(v, 1).ToString("R", CultureInfo.InvariantCulture);

    static void Write(StringBuilder sb, Rect r) =>
      sb.Append(Num(r.X)).Append(',').Append(Num(r.Y)).Append(',').Append(Num(r.W)).Append(',').Append(Num(r.H));

    // The topic's frame: [hovered, selected, keepOut].
    public static void WriteFrame(StringBuilder sb) {
      sb.Append('[');
      if (Hovered == 0) {
        sb.Append("null");
      } else {
        sb.Append('[').Append(Hovered).Append(',').Append(Source).Append(',');
        Write(sb, Anchor);
        sb.Append(']');
      }
      sb.Append(',').Append(Selected).Append(",[");
      for (int i = 0; i < KeepOut.Count; i++) {
        if (i > 0) sb.Append(',');
        sb.Append('[');
        Write(sb, KeepOut[i]);
        sb.Append(']');
      }
      sb.Append("]]");
    }

    public static string Frame() {
      var sb = new StringBuilder();
      WriteFrame(sb);
      return sb.ToString();
    }
  }
}
