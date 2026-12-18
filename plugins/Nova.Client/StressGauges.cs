using System.Collections.Generic;
using KSP.UI.Screens.Flight;
using KSP.UI.Util;
using UnityEngine;
using UnityEngine.UI;
using P = Nova.Protocol.Control;

namespace Nova.Client {

  // The joints' stress as stock's thermal-style bars (design 2026-12-17
  // server physics §5.6; specs/design/vessels.md VES-2): two bars on each
  // joint of the flown vessel that carries a tenth of its strength or more,
  // force below and torque above, at the joint, green to red as the share
  // rises to 1 (it breaks). The shares are the server's, from PartUpdates
  // (PartOutput.gauge, NovaClient.Output): the server sends a joint's gauge
  // only from a tenth, so a part with none has no bars. A bar whose own
  // share is under a tenth is hidden; its place is kept, so which bar is
  // which never changes. Nothing here decides anything.
  //
  // The approach is Longeron's (~/dev/longeron/mod, Integration/
  // StressGauge.cs and StressGaugeSystem.cs; credit to it): stock's
  // TemperatureGaugeSystem.temperatureGaugePrefab is cloned for its look,
  // its TemperatureGauge component (wired to the part's temperatures) taken
  // off, the clone put under stock's gauge system's transform so it is on
  // the same canvas, and its Slider driven directly. The bars do not go
  // with stock's own thermal gauges: the player's setting for those
  // (GameSettings.TEMPERATURE_GAUGES_MODE) only stops stock making its
  // gauges, and leaves the system's object, and so these, as they are;
  // hiding the UI (F2) hides both. Where it differs:
  // Longeron skips packed vessels and draws its own shares, while here every
  // vessel is a packed puppet (the server's physics) and the shares come
  // from the server; and bars are made only for joints that have a gauge,
  // not two for every part.
  //
  // Stock's limits, kept (TemperatureGaugeSystem, TemperatureGauge): bars
  // are drawn for the active vessel only, in flight with the flight camera
  // (not in map view or IVA), never for a part off screen or behind the
  // camera, and at most one pair per joint. Stock draws its own thermal
  // bars for the same vessel; on packed puppets KSP's thermal integration
  // does not run, so they stay at whatever the part's temperatures were and
  // under their threshold, and the two never meet in practice. If they do,
  // ours sit at the joint and stock's at the part's centre.
  public sealed class StressGauges : MonoBehaviour {
    // Design §5.6: a joint's bar is shown from a tenth of its strength.
    const float Shown = 0.1f;
    // Pixels between the force bar and the torque bar above it
    // (Longeron's).
    const float TorqueOffsetPx = 16f;

    sealed class Bar {
      public GameObject Root;
      public RectTransform Rect;
      public Slider Slider;
      public Image Fill;
      public float Value;
      public bool Visible;
    }

    sealed class Pair {
      public Part Part;
      public Bar Force;
      public Bar Torque;
    }

    readonly Dictionary<uint, Pair> pairs = new Dictionary<uint, Pair>();
    readonly HashSet<uint> seen = new HashSet<uint>();
    readonly List<uint> gone = new List<uint>();

    static StressGauges instance;

    void Awake() { instance = this; }

    void OnDestroy() {
      Clear();
      if (instance == this) instance = null;
    }

    void Update() {
      // FlightGlobals.ActiveVessel throws while KSP loads (no FlightGlobals
      // yet): ask it only in flight.
      if (!HighLogic.LoadedSceneIsFlight || !FlightGlobals.ready) {
        Clear();
        return;
      }
      Vessel active = FlightGlobals.ActiveVessel;
      TemperatureGaugeSystem stock = TemperatureGaugeSystem.Instance;
      Camera camera = FlightCamera.fetch != null ? FlightCamera.fetch.mainCamera : null;
      if (active == null || stock == null
          || stock.temperatureGaugePrefab == null || camera == null || CameraManager.Instance == null
          || CameraManager.Instance.currentCameraMode != CameraManager.CameraMode.Flight) {
        Clear();
        return;
      }
      seen.Clear();
      foreach (Part part in active.parts) {
        if (part == null || part.parent == null) continue;
        P.PartOutput output = NovaClient.Output(part.persistentId);
        P.JointGauge gauge = output != null ? output.Gauge : null;
        if (gauge == null || Mathf.Max(gauge.Force, gauge.Torque) < Shown) continue;
        uint id = part.persistentId;
        seen.Add(id);
        if (!pairs.TryGetValue(id, out Pair pair) || pair.Part != part) {
          if (pair != null) DestroyPair(pair);
          pair = new Pair { Part = part, Force = Make(stock), Torque = Make(stock) };
          pairs[id] = pair;
        }
        bool onScreen = false;
        Vector3 ui = RectUtil.WorldToUISpacePos(JointPosition(part), camera, MainCanvasUtil.MainCanvasRect, ref onScreen);
        Place(pair.Force, ui, gauge.Force, onScreen);
        Place(pair.Torque, ui + new Vector3(0f, TorqueOffsetPx, 0f), gauge.Torque, onScreen);
      }
      gone.Clear();
      foreach (KeyValuePair<uint, Pair> kv in pairs) if (!seen.Contains(kv.Key)) gone.Add(kv.Key);
      foreach (uint id in gone) {
        DestroyPair(pairs[id]);
        pairs.Remove(id);
      }
    }

    // A clone of stock's thermal bar with stock's thermal logic taken off.
    static Bar Make(TemperatureGaugeSystem stock) {
      GameObject clone = Instantiate(stock.temperatureGaugePrefab.gameObject);
      TemperatureGauge inherited = clone.GetComponent<TemperatureGauge>();
      if (inherited != null) DestroyImmediate(inherited);
      clone.transform.SetParent(stock.transform, worldPositionStays: false);
      clone.name = "NovaStressGauge";
      Slider slider = clone.GetComponentInChildren<Slider>(includeInactive: true);
      var bar = new Bar {
        Root = clone,
        Rect = clone.GetComponent<RectTransform>(),
        Slider = slider,
        Fill = slider != null && slider.fillRect != null ? slider.fillRect.GetComponent<Image>() : null,
      };
      Show(bar, false);
      return bar;
    }

    static void Place(Bar bar, Vector3 ui, float share, bool onScreen) {
      bool visible = onScreen && share >= Shown && bar.Slider != null && bar.Rect != null;
      if (visible) {
        float value = Mathf.Clamp01(share);
        bar.Rect.localPosition = ui;
        bar.Slider.value = value;
        if (bar.Fill != null) bar.Fill.color = Color.Lerp(Color.green, Color.red, value);
        bar.Value = value;
      }
      Show(bar, visible);
    }

    static void Show(Bar bar, bool visible) {
      bar.Visible = visible;
      if (bar.Slider != null && bar.Slider.gameObject.activeSelf != visible) bar.Slider.gameObject.SetActive(visible);
    }

    // Where the joint to the parent is: the attach node the two share,
    // else the middle between them (a surface attachment reports its own
    // node; a part placed without one has neither).
    static Vector3 JointPosition(Part part) {
      AttachNode node = part.FindAttachNodeByPart(part.parent);
      if (node == null && part.srfAttachNode != null && part.srfAttachNode.attachedPart == part.parent) node = part.srfAttachNode;
      if (node != null) return part.transform.TransformPoint(node.position);
      return Vector3.Lerp(part.transform.position, part.parent.transform.position, 0.5f);
    }

    static void DestroyPair(Pair pair) {
      if (pair.Force.Root != null) Object.Destroy(pair.Force.Root);
      if (pair.Torque.Root != null) Object.Destroy(pair.Torque.Root);
    }

    void Clear() {
      if (pairs.Count == 0) return;
      foreach (Pair pair in pairs.Values) DestroyPair(pair);
      pairs.Clear();
    }

    // For the test hooks and `nova-dbg ksp`: every pair drawn, by part id:
    // [force, torque, force shown, torque shown].
    public static Dictionary<string, object> State() {
      var state = new Dictionary<string, object>();
      if (instance == null) return state;
      foreach (KeyValuePair<uint, Pair> kv in instance.pairs) {
        state[kv.Key.ToString()] = new List<object> { kv.Value.Force.Value, kv.Value.Torque.Value, kv.Value.Force.Visible, kv.Value.Torque.Visible };
      }
      return state;
    }
  }
}
