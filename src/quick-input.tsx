import React from 'react'
import { createRoot } from 'react-dom/client'
import './index.css'
import { QuickInputWindow } from './ui/QuickInputWindow'
import { ErrorBoundary } from './ui/ErrorBoundary'
import { bootstrapConfig } from './utils/store'
import { log } from './utils/log'

// 创建应用实例
const root = createRoot(document.getElementById('root')!)

// 异步初始化配置
async function initializeQuickInput() {
  try {
    console.log('🚀 Initializing QuickInput window...')
    await bootstrapConfig()
    console.log('✅ QuickInput config bootstrap completed')
    await log('INFO', 'quick_input_initialized')
    
    // 配置加载完成后渲染快速输入窗口
    root.render(
      <ErrorBoundary>
        <div className="h-screen w-screen bg-transparent">
          <QuickInputWindow />
        </div>
      </ErrorBoundary>
    )
  } catch (error) {
    console.error('❌ QuickInput bootstrap failed:', error)
    await log('ERROR', 'quick_input_bootstrap_failed', error)
    // 即使配置失败也要渲染应用
    root.render(
      <ErrorBoundary>
        <div className="h-screen w-screen bg-transparent">
          <QuickInputWindow />
        </div>
      </ErrorBoundary>
    )
  }
}

// 立即启动初始化
initializeQuickInput()
