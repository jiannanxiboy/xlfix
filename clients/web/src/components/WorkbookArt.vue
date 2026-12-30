<template>
  <svg viewBox="0 0 238 160" fill="none" aria-hidden="true" class="book-art">
    <defs>
      <linearGradient id="folder" x2=".3" y2="1">
        <stop stop-color="#65e6b4"/><stop offset="1" stop-color="#008966"/>
      </linearGradient>
      <linearGradient id="paper" x1=".2" y1="0" x2=".75" y2="1">
        <stop stop-color="#fff"/><stop offset=".5" stop-color="#fcfffe"/><stop offset="1" stop-color="#c2f7e5"/>
      </linearGradient>
      <linearGradient id="glass" x1=".22" y1=".05" x2=".4" y2="1">
        <stop stop-color="#75edc5" stop-opacity=".83"/><stop offset=".55" stop-color="#29c995" stop-opacity=".94"/>
        <stop offset="1" stop-color="#0da779"/>
      </linearGradient>
      <linearGradient id="rim" x2=".5" y2="1">
        <stop stop-color="#fff"/><stop offset="1" stop-color="#8af4c8" stop-opacity=".6"/>
      </linearGradient>
      <linearGradient id="seal" x1=".25" y1="0" x2=".7" y2="1">
        <stop stop-color="#18ba83"/><stop offset="1" stop-color="#038758"/>
      </linearGradient>
      <filter id="depth" x="-40%" y="-40%" width="180%" height="210%">
        <feDropShadow dx="0" dy="6" stdDeviation="5" flood-color="#02523d" flood-opacity=".19"/>
      </filter>
      <filter id="soft" x="-50%" width="200%" y="-200%" height="500%"><feGaussianBlur stdDeviation="6"/></filter>
      <path id="glint" d="M0 -10 Q1 -1 9 0 Q1 1 0 10 Q-1 1 -9 0 Q-1 -1 0 -10"/>
    </defs>
    <ellipse cx="121" cy="140" rx="66" ry="7" filter="url(#soft)" fill="#158961" fill-opacity=".21"/>
    <g transform="rotate(-6 118 89)">
      <path d="M48 48Q48 38 59 38H95Q101 38 105 43L112 50H175Q186 50 186 61V123Q186 137 174 137H62Q48 137 48 124Z" fill="url(#folder)" stroke="#39bd92"/>
      <path d="M51 48Q51 40 60 40H93" stroke="#c0ffe4" stroke-width="1.6" stroke-linecap="round"/>
    </g>
    <g transform="rotate(8 123 70)" filter="url(#depth)">
      <rect x="79" y="12" width="92" height="114" rx="10" fill="url(#paper)" stroke="#d6ebe3"/>
      <path d="M93 28H130" stroke="#129b71" stroke-width="6" stroke-linecap="round"/>
      <rect x="91" y="40" width="68" height="54" rx="4" fill="#def7ed" stroke="#9cdcca"/>
      <path d="M91 45Q91 40 96 40H154Q159 40 159 45V52H91Z" fill="#49c798"/>
      <path d="M91 66H159M91 80H159M112 52V94M136 52V94" stroke="#8bd4b9" stroke-width="1.5"/>
      <path d="M112 40V52M136 40V52" stroke="#cff8ec" stroke-width="1.5"/>
    </g>
    <path d="M49 86Q47 75 58 75H107Q114 75 119 70L124 65Q128 61 135 61H187Q199 61 196 74L185 125Q183 137 170 137H70Q58 137 56 125Z"
      fill="url(#glass)" stroke="url(#rim)" stroke-width="1.8" filter="url(#depth)"/>
    <path d="M78 136H168Q180 136 183 127" stroke="#0a9665" stroke-linecap="round" opacity=".38"/>
    <g filter="url(#depth)">
      <circle cx="175" cy="116" r="26" fill="white"/>
      <circle cx="175" cy="116" r="22.5" fill="url(#seal)"/>
      <path d="M165 116L172 123L186 109" stroke="white" stroke-width="5" stroke-linecap="round" stroke-linejoin="round"/>
    </g>
    <use href="#glint" transform="translate(39 64) scale(1.15)" fill="#36bf92"/>
    <use href="#glint" transform="translate(195 31) scale(.82)" fill="#62d7b0"/>
    <use href="#glint" transform="translate(207 49) scale(.44)" fill="#1bb084"/>
    <circle cx="208" cy="88" r="2.3" fill="#8ee2c6"/><circle cx="36" cy="103" r="2" fill="#62cfa9"/>
  </svg>
</template>
