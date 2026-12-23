<script lang="ts">
  import "../app.css";
  import { onMount } from "svelte";
  import { app, applyTheme } from "$lib/stores/app.svelte";

  let { children } = $props();

  onMount(() => {
    void app.load();

    const media = window.matchMedia("(prefers-color-scheme: dark)");
    const onSchemeChange = () => {
      if (!app.settings || app.settings.theme === "system") {
        applyTheme("system");
      }
    };
    media.addEventListener("change", onSchemeChange);
    return () => media.removeEventListener("change", onSchemeChange);
  });
</script>

{@render children()}
