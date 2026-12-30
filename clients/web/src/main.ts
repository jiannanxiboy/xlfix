import { createApp } from "vue"
import App from "./App.vue"
import { browser } from "./hosts/browser"
import "./style.css"

createApp(App, { host: browser }).mount("#app")
