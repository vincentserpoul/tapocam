import type { Call } from "./api";

/** A camera setting: how to read it and how to write it. */
export type Setting = {
  id: string;
  label: string;
  group: "Privacy" | "Detection" | "Audio" | "Image" | "Alarm" | "Recording" | "Device";
  get: Call;
  /** Dotted path into the get result. */
  path: string;
  /** Turns the value at `path` into the setting's string (default: strings as is). */
  read?: (raw: unknown) => string | undefined;
  set: (v: string) => Call;
  /** Toggle (on/off) unless options or a range are given. */
  options?: [string, string][];
  range?: [number, number];
};

const onOff = (method: string, root: string, section: string): Pick<Setting, "get" | "path" | "set"> => ({
  get: { method: `get${method}`, params: { [root]: { name: [section] } } },
  path: `${root}.${section}.enabled`,
  set: (v) => ({ method: `set${method}`, params: { [root]: { [section]: { enabled: v } } } }),
});

/** An on/off field that is not called `enabled`. */
const flag = (
  method: string,
  get: Call["params"],
  root: string,
  section: string,
  key: string,
): Pick<Setting, "get" | "path" | "set"> => ({
  get: { method: `get${method}`, params: get },
  path: `${root}.${section}.${key}`,
  set: (v) => ({ method: `set${method}`, params: { [root]: { [section]: { [key]: v } } } }),
});

const SMART_TRACK = { smart_track: { name: ["smart_track_info"] } };
const track = (id: string, label: string, key: string): Setting => ({
  id,
  label,
  group: "Detection",
  ...flag("SmartTrackConfig", SMART_TRACK, "smart_track", "smart_track_info", key),
});

const ALARM_INFO = { msg_alarm: { name: ["chn1_msg_alarm_info"] } };
const alarmInfo = (key: string): Pick<Setting, "get" | "path" | "set"> => ({
  get: { method: "getAlertConfig", params: ALARM_INFO },
  path: `msg_alarm.chn1_msg_alarm_info.${key}`,
  set: (v) => ({ method: "setAlertConfig", params: { msg_alarm: { chn1_msg_alarm_info: { [key]: v } } } }),
});

/** Which detections sound the alarm (the camera keeps a list of {name, enabled}). */
const trigger = (name: string, label: string): Setting => ({
  id: `alarm-${name}`,
  label: `Alarm on ${label}`,
  group: "Alarm",
  get: { method: "getAlertEventType", params: { msg_alarm: { table: "msg_alarm_type" } } },
  path: "msg_alarm.msg_alarm_type",
  read: (raw) =>
    Array.isArray(raw) ? (raw as { name: string; enabled: string }[]).find((t) => t.name === name)?.enabled : undefined,
  set: (v) => ({ method: "setAlertEventType", params: { msg_alarm: { msg_alarm_type: [{ name, enabled: v }] } } }),
});

const SENSITIVITY: Record<string, string> = { low: "20", normal: "50", high: "80" };

export const SETTINGS: Setting[] = [
  { id: "privacy", label: "Privacy mode", group: "Privacy", ...onOff("LensMaskConfig", "lens_mask", "lens_mask_info") },
  { id: "motion", label: "Motion", group: "Detection", ...onOff("DetectionConfig", "motion_detection", "motion_det") },
  {
    id: "person",
    label: "Person",
    group: "Detection",
    ...onOff("PersonDetectionConfig", "people_detection", "detection"),
  },
  { id: "pet", label: "Pet", group: "Detection", ...onOff("PetDetectionConfig", "pet_detection", "detection") },
  {
    id: "vehicle",
    label: "Vehicle",
    group: "Detection",
    ...onOff("VehicleDetectionConfig", "vehicle_detection", "detection"),
  },
  { id: "babycry", label: "Baby crying", group: "Detection", ...onOff("BCDConfig", "sound_detection", "bcd") },
  {
    id: "bark",
    label: "Dog barking",
    group: "Detection",
    ...onOff("BarkDetectionConfig", "bark_detection", "detection"),
  },
  {
    id: "meow",
    label: "Cat meowing",
    group: "Detection",
    ...onOff("MeowDetectionConfig", "meow_detection", "detection"),
  },
  {
    id: "glass",
    label: "Glass breaking",
    group: "Detection",
    ...onOff("GlassDetectionConfig", "glass_detection", "detection"),
  },
  {
    id: "tamper",
    label: "Tampering",
    group: "Detection",
    ...onOff("TamperDetectionConfig", "tamper_detection", "tamper_det"),
  },
  {
    id: "linecross",
    label: "Line crossing",
    group: "Detection",
    ...onOff("LinecrossingDetectionConfig", "linecrossing_detection", "detection"),
  },
  {
    id: "track",
    label: "Auto-track people",
    group: "Detection",
    ...onOff("TargetTrackConfig", "target_track", "target_track_info"),
  },
  track("track-people", "Track people", "people_enabled"),
  track("track-pet", "Track pets", "pet_enabled"),
  track("track-vehicle", "Track vehicles", "vehicle_enabled"),
  {
    id: "motion-sens",
    label: "Motion sensitivity",
    group: "Detection",
    get: { method: "getDetectionConfig", params: { motion_detection: { name: ["motion_det"] } } },
    path: "motion_detection.motion_det.sensitivity",
    set: (v) => ({
      method: "setDetectionConfig",
      params: { motion_detection: { motion_det: { sensitivity: v, digital_sensitivity: SENSITIVITY[v] ?? "50" } } },
    }),
    options: [
      ["low", "Low"],
      ["normal", "Normal"],
      ["high", "High"],
    ],
  },
  {
    id: "speaker",
    label: "Speaker volume",
    group: "Audio",
    get: { method: "getAudioConfig", params: { audio_config: { name: ["speaker", "microphone"] } } },
    path: "audio_config.speaker.volume",
    set: (v) => ({ method: "setSpeakerVolume", params: { audio_config: { speaker: { volume: v } } } }),
    range: [0, 100],
  },
  {
    id: "mic",
    label: "Microphone volume",
    group: "Audio",
    get: { method: "getAudioConfig", params: { audio_config: { name: ["speaker", "microphone"] } } },
    path: "audio_config.microphone.volume",
    set: (v) => ({ method: "setMicrophoneVolume", params: { audio_config: { microphone: { volume: v } } } }),
    range: [0, 100],
  },
  {
    id: "night",
    label: "Night vision",
    group: "Image",
    get: { method: "getNightVisionModeConfig", params: { image: { name: "switch" } } },
    path: "image.switch.night_vision_mode",
    set: (v) => ({ method: "setNightVisionModeConfig", params: { image: { switch: { night_vision_mode: v } } } }),
    options: [
      ["inf_night_vision", "Infrared"],
      ["wtl_night_vision", "Full colour"],
      ["md_night_vision", "Smart"],
    ],
  },
  {
    id: "flip",
    label: "Flip image",
    group: "Image",
    get: { method: "getNightVisionModeConfig", params: { image: { name: "switch" } } },
    path: "image.switch.flip_type",
    set: (v) => ({ method: "setRotationStatus", params: { image: { switch: { flip_type: v } } } }),
    options: [
      ["off", "Normal"],
      ["center", "Flipped"],
    ],
  },
  {
    id: "antiflicker",
    label: "Anti-flicker",
    group: "Image",
    get: { method: "getLightFrequencyInfo", params: { image: { name: "common" } } },
    path: "image.common.light_freq_mode",
    set: (v) => ({ method: "setLightFrequencyInfo", params: { image: { common: { light_freq_mode: v } } } }),
    options: [
      ["auto", "Auto"],
      ["50", "50 Hz"],
      ["60", "60 Hz"],
    ],
  },
  {
    id: "ldc",
    label: "Lens distortion correction",
    group: "Image",
    ...flag("Ldc", { image: { name: ["switch"] } }, "image", "switch", "ldc"),
  },
  {
    id: "osd",
    label: "Date on picture",
    group: "Image",
    get: { method: "getOsd", params: { OSD: { name: ["date", "week", "font"], table: ["label_info"] } } },
    path: "OSD.date.enabled",
    set: (v) => ({ method: "setOsd", params: { OSD: { date: { enabled: v }, week: { enabled: v } } } }),
  },
  {
    id: "alarm",
    label: "Siren on detection",
    group: "Alarm",
    get: { method: "getAlertConfig", params: { msg_alarm: { name: ["chn1_msg_alarm_info"] } } },
    path: "msg_alarm.chn1_msg_alarm_info.enabled",
    set: (v) => ({ method: "setAlertConfig", params: { msg_alarm: { chn1_msg_alarm_info: { enabled: v } } } }),
  },
  {
    id: "alarm-mode",
    label: "Alarm type",
    group: "Alarm",
    ...alarmInfo("alarm_mode"),
    read: (raw) => (Array.isArray(raw) ? [...raw].sort().join("+") || undefined : undefined),
    set: (v) => ({
      method: "setAlertConfig",
      params: { msg_alarm: { chn1_msg_alarm_info: { alarm_mode: v.split("+") } } },
    }),
    options: [
      ["sound", "Siren"],
      ["light", "Light"],
      ["light+sound", "Siren and light"],
    ],
  },
  {
    id: "alarm-volume",
    label: "Siren volume",
    group: "Alarm",
    ...alarmInfo("alarm_volume"),
    options: [
      ["low", "Low"],
      ["normal", "Normal"],
      ["high", "High"],
    ],
  },
  {
    id: "alarm-duration",
    label: "Alarm duration",
    group: "Alarm",
    ...alarmInfo("alarm_duration"),
    options: [
      ["0", "Camera default"],
      ["10", "10 s"],
      ["30", "30 s"],
      ["60", "1 min"],
    ],
  },
  trigger("people_detection", "person"),
  trigger("pet_detection", "pet"),
  trigger("vehicle_detection", "vehicle"),
  trigger("motion_detection", "motion"),
  trigger("bark_detection", "barking"),
  trigger("meow_detection", "meowing"),
  trigger("glass_detection", "glass break"),
  trigger("tamper_detection", "tampering"),
  trigger("linecrossing_detection", "line crossing"),
  {
    id: "record",
    label: "Record to SD card",
    group: "Recording",
    get: { method: "getRecordPlan", params: { record_plan: { name: ["chn1_channel"] } } },
    path: "record_plan.chn1_channel.enabled",
    set: (v) => ({ method: "setRecordPlan", params: { record_plan: { chn1_channel: { enabled: v } } } }),
  },
  {
    id: "loop",
    label: "Overwrite oldest when full",
    group: "Recording",
    ...flag(
      "CircularRecordingConfig",
      { harddisk_manage: { name: "harddisk" } },
      "harddisk_manage",
      "harddisk",
      "loop",
    ),
  },
  { id: "led", label: "Status LED", group: "Device", ...onOff("LedStatus", "led", "config") },
];
