import { mount } from 'svelte'
import './app.css'
import CapabilityApp from './capabilityApp.svelte'

const app = mount(CapabilityApp, {
  target: document.getElementById('app')!,
})

export default app