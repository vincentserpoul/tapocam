import type { Call } from "./api";

/** A camera setting: how to read it and how to write it. */
export type Setting = {
  id: string;
  label: string;
  group: "Privacy" | "Detection" | "Audio" | "Image" | "Alarm" | "Device";
  get: Call;
  /** Dotted path into the get result. */
  path: string;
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
    id: "alarm",
    label: "Siren on detection",
    group: "Alarm",
    get: { method: "getAlertConfig", params: { msg_alarm: { name: ["chn1_msg_alarm_info"] } } },
    path: "msg_alarm.chn1_msg_alarm_info.enabled",
    set: (v) => ({ method: "setAlertConfig", params: { msg_alarm: { chn1_msg_alarm_info: { enabled: v } } } }),
  },
  { id: "led", label: "Status LED", group: "Device", ...onOff("LedStatus", "led", "config") },
];
