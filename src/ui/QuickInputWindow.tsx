import React, { useState, useEffect, useRef } from 'react'
import { useStore } from '../utils/store'
import { streamChatWithMCP } from '../utils/proxy'
import { IconSend } from './icons'
import { invoke } from '@tauri-apps/api/core'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { log } from '../utils/log'
import type { Message } from './App'

export const QuickInputWindow: React.FC = () => {
  const [input, setInput] = useState('')
  const [isGenerating, setIsGenerating] = useState(false)
  const inputRef = useRef<HTMLInputElement>(null)
  const { config } = useStore()

  // 强制重新加载配置
  useEffect(() => {
    const reloadConfig = async () => {
      try {
        const { bootstrapConfig } = await import('../utils/store')
        await bootstrapConfig()
        console.log('🔄 Config reloaded in QuickInputWindow')
      } catch (error) {
        console.error('❌ Failed to reload config:', error)
      }
    }
    reloadConfig()
  }, [])

  // 调试：打印当前配置
  useEffect(() => {
    console.log('🔧 QuickInputWindow config:', {
      provider: config.provider,
      baseUrl: config.baseUrl,
      hasApiKey: !!config.apiKey,
      apiKeyLength: config.apiKey?.length || 0,
      apiKeyPreview: config.apiKey ? `${config.apiKey.substring(0, 8)}...` : 'undefined',
      model: config.model,
      modelsCount: config.models?.length || 0,
      fullConfig: config
    })
  }, [config])

  // 组件挂载时自动聚焦
  useEffect(() => {
    if (inputRef.current) {
      inputRef.current.focus()
    }
  }, [])

  // 监听ESC键隐藏窗口
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      if (e.key === 'Escape') {
        hideWindow()
      }
    }
    
    document.addEventListener('keydown', handleKeyDown)
    return () => document.removeEventListener('keydown', handleKeyDown)
  }, [])

  const hideWindow = async () => {
    try {
      const window = getCurrentWindow()
      await window.hide()
      setInput('')
      setIsGenerating(false)
    } catch (error) {
      await log('ERROR', 'hide_quick_window_failed', { error: String(error) })
    }
  }

  const handleSend = async () => {
    if (!input.trim() || isGenerating) return

    const userInput = input.trim()
    
    // 获取当前模型配置 - 优先使用有API Key的模型
    let currentModel = config.model || 'gpt-3.5-turbo'
    let modelConfig = config.models?.find(m => m.name === currentModel)
    
    // 如果当前模型没有API Key，尝试找一个有API Key的模型
    if (!modelConfig?.apiKey && !config.apiKey) {
      const modelWithApiKey = config.models?.find(m => m.apiKey && m.apiKey.trim() !== '')
      if (modelWithApiKey) {
        currentModel = modelWithApiKey.name
        modelConfig = modelWithApiKey
        console.log('🔄 Switched to model with API Key:', currentModel)
      }
    }
    
    const modelBaseUrl = modelConfig?.baseUrl || config.baseUrl
    const modelProvider = modelConfig?.provider || config.provider
    
    const modelSpecificConfig = { 
      ...config, 
      baseUrl: modelBaseUrl, 
      provider: modelProvider,
      apiKey: modelConfig?.apiKey || config.apiKey
    }

    // 调试：打印API Key信息
    console.log('🔑 API Key debug:', {
      configApiKey: config.apiKey,
      modelConfigApiKey: modelConfig?.apiKey,
      finalApiKey: modelSpecificConfig.apiKey,
      hasApiKey: !!modelSpecificConfig.apiKey,
      apiKeyLength: modelSpecificConfig.apiKey?.length || 0
    })

    // 检查API Key（但不阻止执行，让后端处理错误）
    if (!modelSpecificConfig.apiKey || modelSpecificConfig.apiKey.trim() === '') {
      await log('WARN', 'quick_input_no_api_key', { provider: modelProvider })
      console.warn('⚠️ No API Key configured, request will likely fail')
    }

    setInput('')
    setIsGenerating(true)

    try {
      await log('INFO', 'quick_input_send_start', { 
        model: currentModel, 
        input: userInput,
        hasApiKey: !!modelSpecificConfig.apiKey,
        apiKeyLength: modelSpecificConfig.apiKey?.length || 0
      })

      // 构建消息历史（只包含当前输入）
      const messages: Message[] = [{ role: 'user', content: userInput }]
      
      let fullResponse = ''
      
      // 流式接收AI回复 - 使用与主界面相同的streamChatWithMCP函数
      for await (const chunk of streamChatWithMCP({
        config: modelSpecificConfig,
        messages: messages,
        model: currentModel,
        think: false, // 快速输入模式不使用思考模式
        mcpEnabled: false // 快速输入模式不使用MCP
      })) {
        fullResponse += chunk
      }

      // 将AI回复模拟输入到当前光标位置
      if (fullResponse.trim()) {
        await invoke('simulate_text_input', { text: fullResponse })
        await log('INFO', 'quick_input_output_success', { 
          model: currentModel, 
          inputLength: userInput.length,
          outputLength: fullResponse.length 
        })
      }

      // 保持窗口显示，重新聚焦到输入框方便继续使用
      if (inputRef.current) {
        inputRef.current.focus()
      }

    } catch (error) {
      await log('ERROR', 'quick_input_send_error', { error: String(error) })
      setIsGenerating(false)
    }
  }

  return (
    <div className="h-[72px] bg-gray-100 rounded-[24px] flex items-center px-6 gap-3">
      <input
        ref={inputRef}
        className="flex-1 bg-transparent outline-none text-gray-700 placeholder-gray-400"
        placeholder="输入内容，AI 将在光标处回复..."
        value={input}
        onChange={(e) => setInput(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === 'Enter' && !e.shiftKey) {
            e.preventDefault()
            handleSend()
          } else if (e.key === 'Escape') {
            e.preventDefault()
            hideWindow()
          }
        }}
        disabled={isGenerating}
      />
      <button
        className={`w-10 h-10 rounded-full flex items-center justify-center ${
          isGenerating 
            ? 'bg-gray-900 text-white hover:bg-gray-800' 
            : 'bg-gray-900 text-white hover:bg-gray-800'
        }`}
        onClick={handleSend}
        disabled={isGenerating}
        aria-label={isGenerating ? '生成中...' : '发送'}
      >
        {isGenerating ? (
          <div className="w-4 h-4 border-2 border-white/30 border-t-white rounded-full animate-spin" />
        ) : (
          <IconSend className="w-5 h-5" />
        )}
      </button>
    </div>
  )
}
