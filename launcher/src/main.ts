import { mount } from 'svelte'
import './styles/tokens.css'
import './styles/fonts.css'
import './styles/base.css'
import './styles/transitions.css'
import App from './app/App.svelte'

const target = document.getElementById('app')
if (!target) throw new Error('#app is missing from index.html')

mount(App, { target })
