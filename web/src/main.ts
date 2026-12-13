import { mount } from "svelte";
import App from "./App.svelte";
import "./app.css";

// Session expired (OIDC on the hub): go through the login again.
const realFetch = window.fetch.bind(window);
window.fetch = async (...args: Parameters<typeof fetch>) => {
  const r = await realFetch(...args);
  if (r.status === 401) location.assign("/auth/login");
  return r;
};

if ("serviceWorker" in navigator && location.protocol === "https:") {
  navigator.serviceWorker.register("/sw.js");
}

export default mount(App, { target: document.getElementById("app") as HTMLElement });
