/** Entry point for the always-on-top mini window. */
import { mount } from 'svelte';
import Mini from './Mini.svelte';

const target = document.getElementById('mini');
if (!target) throw new Error('missing #mini element');

export default mount(Mini, { target });
