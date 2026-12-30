import { createApp } from "vue"
import App from "./App.vue"
import { excel } from "./hosts/excel"
import "./style.css"

createApp(App, { host: excel }).mount("#app")
