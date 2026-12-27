import { UploadCloud } from 'lucide-react'
import { useDropzone } from 'react-dropzone'
export function UploadDropzone({ dragging, onDrag, onFiles }: { dragging: boolean; onDrag: (value: boolean) => void; onFiles: (files: File[]) => void }) {
  const { getRootProps, getInputProps, open } = useDropzone({ accept: { 'image/*': [] }, multiple: true, noClick: true, onDragEnter: () => onDrag(true), onDragOver: () => onDrag(true), onDragLeave: () => onDrag(false), onDrop: files => { onDrag(false); onFiles(files) } })
  return <div {...getRootProps()} className={`dropzone ${dragging ? 'dragging' : ''}`}><div className="upload-icon"><UploadCloud size={28}/></div><h2>把图片拖到这里</h2><p>或 <button className="text-btn" onClick={open}>点击选择文件</button>，也可以直接粘贴</p><small>支持 PNG、JPG、GIF、WEBP 等图片格式</small><input {...getInputProps()}/></div>
}
