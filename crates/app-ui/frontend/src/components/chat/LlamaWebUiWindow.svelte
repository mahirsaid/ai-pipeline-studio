<script lang="ts">
  import type { ModelSessionDescriptor } from '../../lib/tauri';

  interface Props {
    descriptor: ModelSessionDescriptor;
    warming: boolean;
    iframeKey: number;
  }

  let { descriptor, warming, iframeKey }: Props = $props();
</script>

{#if warming && !descriptor.running}
  <div class="flex flex-1 items-center justify-center p-8 text-xs text-slate-400">
    Loading {descriptor.model_name} into llama-server...
  </div>
{:else if descriptor.running && descriptor.webui_url}
  {#key `${descriptor.webui_url}:${iframeKey}`}
    <iframe
      title="llama.cpp WebUI"
      src={descriptor.webui_url}
      class="h-full w-full flex-1 border-0 bg-slate-950"
      allow="clipboard-read; clipboard-write"
    ></iframe>
  {/key}
{:else}
  <div class="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
    <p class="text-xs text-slate-400">
      llama-server is currently stopped. Click <strong class="text-slate-200">Start Server</strong> above to launch the embedded llama.cpp WebUI.
    </p>
  </div>
{/if}